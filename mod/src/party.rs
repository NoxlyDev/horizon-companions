//! The player's party: up to six creatures, kept on the player and sent to their
//! own client. The server owns every change.

use mod_api::{
    AttachmentCodec, AttachmentError, Compound, EntityUuid, Holder, OwnerAttachmentType, PlayerRef,
    ServerHost, SpawnReason, Tag, Text,
};

use crate::data::Species;
use crate::model::SPECIES;
use crate::{duel, stats};

pub const SIZE: usize = 6;
/// The longest nickname, in characters.
pub const NAME_MAX: usize = 14;

#[derive(Clone)]
pub struct Member {
    pub species: usize,
    pub level: i32,
    /// Experience towards the next level.
    pub xp: i32,
    pub health: f32,
    /// The UUID of its entity while it is out, 0 in its ball.
    pub out: u128,
    /// The player's own name for it, empty for none.
    pub nick: String,
}

impl Member {
    /// One new to the party, in its ball and unnamed.
    pub fn new(species: usize, level: i32, health: f32) -> Self {
        Self { species, level, xp: 0, health, out: 0, nick: String::new() }
    }
    pub fn species(&self) -> &'static Species {
        &SPECIES[self.species]
    }
    pub fn name(&self) -> &str {
        if self.nick.is_empty() { self.species().name } else { &self.nick }
    }
    pub fn max_hp(&self) -> f32 {
        stats::max_hp(self.species(), self.level)
    }
}

pub type Party = Vec<Member>;

fn encode(party: &Party) -> Result<Compound, AttachmentError> {
    let mut data: Vec<(_, Tag)> = vec![("size".into(), Tag::Int(party.len() as i32))];
    for (i, m) in party.iter().enumerate() {
        // Species are kept by id, so adding species never reshuffles a party.
        let line = format!(
            "{} {} {} {} {}",
            m.species().id,
            m.level,
            m.health.to_bits(),
            m.out,
            m.nick
        );
        data.push((format!("m{i}").as_str().into(), Tag::String(line.as_str().into())));
        data.push((format!("x{i}").as_str().into(), Tag::Int(m.xp)));
    }
    Ok(data.into_iter().collect())
}

fn decode(data: &Compound) -> Result<Party, AttachmentError> {
    let Some(Tag::Int(size)) = data.get(&"size".into()) else {
        return Err(AttachmentError::Decode);
    };
    let member = |i: i32| {
        let Some(Tag::String(line)) = data.get(&format!("m{i}").as_str().into()) else {
            return None;
        };
        let line = line.to_string().ok()?;
        let mut words = line.splitn(5, ' ');
        let id = words.next()?;
        Some(Member {
            species: SPECIES.iter().position(|s| s.id == id)?,
            level: words.next()?.parse().ok()?,
            // Its own tag: older parties have none.
            xp: match data.get(&format!("x{i}").as_str().into()) {
                Some(Tag::Int(xp)) => (*xp).max(0),
                _ => 0,
            },
            health: f32::from_bits(words.next()?.parse().ok()?),
            out: words.next()?.parse().ok()?,
            // The rest of the line, spaces and all.
            nick: words.next().unwrap_or_default().to_owned(),
        })
    };
    Ok((0..*size).filter_map(member).take(SIZE).collect())
}

pub static PARTY: OwnerAttachmentType<Party> = OwnerAttachmentType::new(
    "companions",
    "party",
    Vec::new,
    AttachmentCodec { encode, decode },
)
.copy_on_death();

pub fn load(host: &mut dyn ServerHost, player: u128) -> Party {
    PARTY.get(host, player).unwrap_or_default()
}

pub fn save(host: &mut dyn ServerHost, player: u128, party: Party) {
    let _ = PARTY.set(host, player, party);
}

fn tell(host: &mut dyn ServerHost, player: PlayerRef, line: String) {
    let _ = player.tell(host, Text::literal(line));
}

/// Sends the creature in `slot` out beside the player, or calls it back.
pub fn toggle(host: &mut dyn ServerHost, player: PlayerRef, slot: usize) {
    let uuid = player.uuid();
    if duel::busy(uuid) {
        return;
    }
    let mut party = load(host, uuid);
    let Some(member) = party.get_mut(slot) else {
        return;
    };
    let Some(level) = player.level(host) else {
        return;
    };
    let name = member.name().to_owned();
    if member.out != 0 {
        if let Some(entity) = level.entity_by_uuid(host, EntityUuid(member.out)) {
            if let Some(health) = host.living(entity).and_then(|l| l.health(host)) {
                member.health = health.max(0.0);
            }
            entity.discard(host);
        }
        member.out = 0;
        tell(host, player, format!("{name}, kembali!"));
    } else if member.health <= 0.0 {
        tell(host, player, format!("{name} pingsan. Tunggu sampai pulih."));
    } else {
        let Some(at) = player.entity().position(host) else {
            return;
        };
        let above = [at[0] + 1.0, at[1] + 0.2, at[2]];
        let species = member.species();
        let Some(mob) = level.spawn_mob(host, species.id, above, SpawnReason::MobSummoned) else {
            return;
        };
        let _ = crate::OWNED.set(host, Holder::Entity(mob.id()), 1);
        stats::set_level(host, mob, species, &name, member.level, Some(member.health));
        member.out = mob.uuid(host).unwrap_or(0);
        tell(host, player, format!("Maju, {name}!"));
    }
    save(host, uuid, party);
}

/// Calls everyone back, quietly.
pub fn recall_all(host: &mut dyn ServerHost, player: PlayerRef) {
    let mut party = load(host, player.uuid());
    let Some(level) = player.level(host) else {
        return;
    };
    for member in party.iter_mut().filter(|m| m.out != 0) {
        if let Some(entity) = level.entity_by_uuid(host, EntityUuid(member.out)) {
            if let Some(health) = host.living(entity).and_then(|l| l.health(host)) {
                member.health = health.max(0.0);
            }
            entity.discard(host);
        }
        member.out = 0;
    }
    save(host, player.uuid(), party);
}

/// Trades two slots.
pub fn swap(host: &mut dyn ServerHost, player: PlayerRef, a: usize, b: usize) {
    // A battle knows its creatures by slot.
    if duel::busy(player.uuid()) {
        return;
    }
    let mut party = load(host, player.uuid());
    if a != b && a < party.len() && b < party.len() {
        party.swap(a, b);
        save(host, player.uuid(), party);
    }
}

/// Names the creature in `slot`; an empty name or the species' own takes it away.
pub fn rename(host: &mut dyn ServerHost, player: PlayerRef, slot: usize, name: &str) {
    let mut party = load(host, player.uuid());
    let Some(member) = party.get_mut(slot) else {
        return;
    };
    member.nick = clean_name(name);
    if member.nick == member.species().name {
        member.nick.clear();
    }
    let out = player.level(host).and_then(|l| l.entity_by_uuid(host, EntityUuid(member.out)));
    if let Some(entity) = out.filter(|_| member.out != 0) {
        stats::set_name(host, entity, member.name(), member.level);
    }
    save(host, player.uuid(), party);
}

/// A name from a client is not to be trusted: no formatting, no control
/// characters, no more than `NAME_MAX`.
fn clean_name(name: &str) -> String {
    let kept: String =
        name.chars().filter(|c| !c.is_control() && *c != '\u{a7}').take(NAME_MAX).collect();
    kept.trim().to_owned()
}

/// Keeps the party in step with the world: health of those out, following the
/// player, fainting, and slow recovery in the ball.
pub fn tick(host: &mut dyn ServerHost, player: PlayerRef, recover: bool) {
    let uuid = player.uuid();
    if duel::busy(uuid) {
        return;
    }
    let Ok(Some(mut party)) = PARTY.get_existing(host, uuid) else {
        return;
    };
    let Some(level) = player.level(host) else {
        return;
    };
    let mut changed = false;
    for member in &mut party {
        if member.out == 0 {
            if recover && member.health < member.max_hp() {
                member.health = (member.health + 1.0).min(member.max_hp());
                changed = true;
            }
            continue;
        }
        let Some(entity) = level.entity_by_uuid(host, EntityUuid(member.out)) else {
            // Unloaded or gone: it is back in its ball.
            member.out = 0;
            changed = true;
            continue;
        };
        let health = host
            .living(entity)
            .and_then(|l| l.health(host))
            .unwrap_or(member.health)
            .max(0.0);
        if health != member.health {
            member.health = health;
            changed = true;
        }
        if health <= 0.0 {
            member.out = 0;
            changed = true;
            continue;
        }
        let (Some(at), Some(owner)) =
            (entity.position(host), player.entity().position(host))
        else {
            continue;
        };
        let far: f64 = (0..3).map(|i| (at[i] - owner[i]).powi(2)).sum();
        if far > 20.0 * 20.0 {
            entity.teleport_to(host, owner, None);
        } else if far > 5.0 * 5.0 {
            if let Some(mob) = host.mob(entity) {
                mob.move_to(host, owner, 1.2);
            }
        }
    }
    if changed {
        save(host, uuid, party);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn party_survives_saving() {
        let member = |nick: &str| Member {
            species: 0,
            level: 9,
            xp: 77,
            health: 12.5,
            out: u128::MAX,
            nick: nick.into(),
        };
        let saved = encode(&vec![member(""), member("Api Kecil Ku")]).unwrap();
        let party = decode(&saved).unwrap();
        assert_eq!(party.len(), 2);
        assert_eq!((party[0].name(), party[1].name()), (SPECIES[0].name, "Api Kecil Ku"));
        assert_eq!((party[1].health, party[1].out, party[1].xp), (12.5, u128::MAX, 77));
    }

    #[test]
    fn reads_a_party_without_nicknames() {
        let line = format!("{} 7 {} 0", SPECIES[0].id, 20f32.to_bits());
        let saved: Compound = [
            ("size".into(), Tag::Int(1)),
            ("m0".into(), Tag::String(line.as_str().into())),
        ]
        .into();
        let party = decode(&saved).unwrap();
        assert_eq!((party[0].level, party[0].health, party[0].nick.as_str()), (7, 20.0, ""));
        assert_eq!(party[0].xp, 0);
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  \u{a7}cMe\nrah  "), "cMerah");
        assert_eq!(clean_name(&"a".repeat(99)).len(), NAME_MAX);
    }
}
