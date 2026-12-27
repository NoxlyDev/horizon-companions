//! Battles on the server: one a player, from the request to the party and the wild
//! creature it leaves behind. Clients only ever send a choice.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

use mod_api::{
    EntityRef, EntityUuid, Holder, HostTransaction, ItemPlace, ItemResource, PayloadCodec,
    PlayerRef, ServerHost, Text, ToClient, VarInt,
};

use crate::bout::{Action, Bout, Effect, Outcome, Step, Unit};
use crate::model::SPECIES;
use crate::{party, stats};

/// How far a wild creature is looked for, and how far either may stray.
const REACH: f64 = 10.0;
const LEASH: f64 = 24.0;

/// A battle's beginning, as the client shows it.
#[derive(PayloadCodec, Clone, Debug)]
pub struct Start {
    pub slot: VarInt,
    pub practice: bool,
    /// The opponent: its entity type, name, elements, level and health.
    pub kind: String,
    pub name: String,
    pub types: String,
    pub level: VarInt,
    pub health: f32,
    pub max: f32,
}

#[derive(PayloadCodec, Clone, Debug)]
pub struct Update {
    pub start: Option<Start>,
    pub steps: Vec<Step>,
}

pub static UPDATE: OnceLock<ToClient<Update>> = OnceLock::new();

struct Session {
    bout: Bout,
    /// The wild creature and where it stood; none in practice.
    wild: Option<(u128, [f64; 3])>,
}

/// Never held over a call to the host: hooks it sets off may ask `busy`.
static SESSIONS: Mutex<Option<HashMap<u128, Session>>> = Mutex::new(None);

fn take(player: u128) -> Option<Session> {
    SESSIONS.lock().unwrap().as_mut()?.remove(&player)
}

fn put(player: u128, session: Session) {
    SESSIONS.lock().unwrap().get_or_insert_default().insert(player, session);
}

pub fn busy(player: u128) -> bool {
    SESSIONS.lock().unwrap().as_ref().is_some_and(|s| s.contains_key(&player))
}

/// Whether the entity is in somebody's battle.
pub fn fighting(entity: u128) -> bool {
    let sessions = SESSIONS.lock().unwrap();
    let mut all = sessions.iter().flat_map(|s| s.values());
    all.any(|s| s.wild.is_some_and(|(id, _)| id == entity))
}

fn send(host: &mut dyn ServerHost, player: PlayerRef, start: Option<Start>, steps: Vec<Step>) {
    if let Some(token) = UPDATE.get() {
        let _ = token.send(host, player, &Update { start, steps });
    }
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

/// The nearest free wild creature: its entity, UUID, species and place.
fn nearest(
    host: &mut dyn ServerHost,
    player: PlayerRef,
) -> Option<(EntityRef, u128, usize, [f64; 3])> {
    let at = player.entity().position(host)?;
    let level = player.level(host)?;
    let mut found = Vec::new();
    for entity in level.entities_in(host, at.map(|v| v - REACH), at.map(|v| v + REACH))? {
        let Some(kind) = entity.kind(host).map(|k| k.id(host).to_string()) else {
            continue;
        };
        let Some(species) = SPECIES.iter().position(|s| s.id == kind) else {
            continue;
        };
        let owned = !matches!(crate::OWNED.has(host, Holder::Entity(entity.id())), Ok(false));
        if owned || entity.is_alive(host) != Some(true) {
            continue;
        }
        let (Some(spot), Some(uuid)) = (entity.position(host), entity.uuid(host)) else {
            continue;
        };
        if !fighting(uuid) && distance(at, spot) <= REACH {
            found.push((distance(at, spot), entity, uuid, species, spot));
        }
    }
    let first = found.into_iter().min_by(|a, b| a.0.total_cmp(&b.0))?;
    Some((first.1, first.2, first.3, first.4))
}

/// Starts a battle with the nearest wild creature, or practice with none near.
pub fn start(host: &mut dyn ServerHost, player: PlayerRef, chosen: usize) {
    let uuid = player.uuid();
    if busy(uuid) {
        end(host, uuid, None);
    }
    party::recall_all(host, player);
    let members = party::load(host, uuid);
    let able = |i: &usize| members.get(*i).is_some_and(|m| m.health > 0.0);
    let Some(slot) = Some(chosen).filter(able).or_else(|| (0..members.len()).find(able)) else {
        let why = if members.is_empty() { "Party masih kosong." } else { "Semua masih pingsan." };
        let _ = player.tell(host, Text::literal(why));
        return;
    };
    let units: Vec<Unit> = members
        .iter()
        .map(|m| Unit::new(m.species(), m.name(), m.level, m.health, m.xp))
        .collect();

    let mut seed = crate::TICKS.load(Ordering::Relaxed) ^ uuid as u64;
    let (foe, wild, kind) = match nearest(host, player) {
        Some((entity, id, index, at)) => {
            seed ^= id as u64;
            let level = stats::level_of(host, entity);
            let species = &SPECIES[index];
            let health = host.living(entity).and_then(|l| l.health(host)).unwrap_or(1.0);
            let foe = Unit::new(species, species.name, level, health, 0);
            (foe, Some((id, at)), species.id)
        }
        None => (Unit::dummy(units[slot].level), None, "minecraft:armor_stand"),
    };
    let start = Start {
        slot: VarInt(slot as i32),
        practice: wild.is_none(),
        kind: kind.to_owned(),
        name: foe.name.clone(),
        types: foe.types.to_owned(),
        level: VarInt(foe.level),
        health: foe.health,
        max: foe.max(),
    };
    let bout = Bout::new(units, slot, foe, wild.is_none(), seed);
    let steps = bout.begin();
    put(uuid, Session { bout, wild });
    send(host, player, Some(start), steps);
}

/// Takes one lantern from the player's inventory.
fn spend_lantern(host: &mut dyn ServerHost, player: PlayerRef) -> bool {
    let slots = player.inventory_slots(host).unwrap_or_default();
    for (slot, stack) in slots {
        if stack.item().id(host) != crate::BALL {
            continue;
        }
        let place = ItemPlace::PlayerSlot { player: player.uuid(), slot: slot as i32 };
        let resource = ItemResource::of(&stack);
        let taken = host.transaction(|host, tx| match place.extract(host, tx, &resource, 1) {
            1 => Ok(()),
            _ => Err(()),
        });
        if taken.is_ok() {
            return true;
        }
    }
    false
}

/// One choice of the player.
pub fn act(host: &mut dyn ServerHost, player: PlayerRef, action: Action) {
    let uuid = player.uuid();
    let Some(mut session) = take(uuid) else {
        // The client believes in a battle that is gone, after a restart say.
        let over = Step { text: "Battle sudah selesai.".into(), effect: Effect::Over };
        send(host, player, None, vec![over]);
        return;
    };
    if session.wild.is_some() && wild_entity(host, player, &session).is_none() {
        put(uuid, session);
        end(host, uuid, Some("Lawanmu pergi."));
        return;
    }
    let steps = if action == Action::Catch && session.bout.may_catch() {
        if party::load(host, uuid).len() >= party::SIZE {
            session.bout.refuse("Party penuh.")
        } else if !spend_lantern(host, player) {
            session.bout.refuse("Tidak punya lentera.")
        } else {
            session.bout.act(action)
        }
    } else {
        session.bout.act(action)
    };
    settle(host, player, &session);
    if session.bout.outcome.is_none() {
        put(uuid, session);
    }
    send(host, player, None, steps);
}

fn wild_entity(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    session: &Session,
) -> Option<EntityRef> {
    let (id, _) = session.wild?;
    let entity = player.level(host)?.entity_by_uuid(host, EntityUuid(id))?;
    (entity.is_alive(host) == Some(true)).then_some(entity)
}

/// Writes a turn's results to the party and the wild creature, so that nothing is
/// won back by leaving. Practice changes nothing.
fn settle(host: &mut dyn ServerHost, player: PlayerRef, session: &Session) {
    if session.bout.practice {
        return;
    }
    let uuid = player.uuid();
    let bout = &session.bout;
    let mut members = party::load(host, uuid);
    // Slots can't move during a battle: `party` refuses while `busy`.
    for (member, unit) in members.iter_mut().zip(&bout.party) {
        member.health = unit.health;
        member.level = unit.level;
        member.xp = unit.xp;
    }
    if let Some(entity) = wild_entity(host, player, session) {
        match bout.outcome {
            Some(Outcome::Won) => {
                entity.discard(host);
            }
            Some(Outcome::Caught) => {
                if entity.discard(host) {
                    let species = SPECIES
                        .iter()
                        .position(|s| bout.foe.species.is_some_and(|f| f.id == s.id))
                        .unwrap_or(0);
                    members.push(party::Member::new(species, bout.foe.level, bout.foe.health));
                }
            }
            _ => {
                if let Some(living) = host.living(entity) {
                    living.set_health(host, bout.foe.health.max(1.0));
                }
            }
        }
    }
    party::save(host, uuid, members);
}

/// Ends a player's battle from outside, telling them `why`. Turns already played
/// have been written.
pub fn end(host: &mut dyn ServerHost, uuid: u128, why: Option<&str>) {
    if take(uuid).is_none() {
        return;
    }
    if let (Some(why), Some(player)) = (why, host.player(uuid)) {
        let over = Step { text: why.to_owned(), effect: Effect::Over };
        send(host, player, None, vec![over]);
    }
}

/// Keeps the wild creatures in place, and ends battles that lost a side.
pub fn tick(host: &mut dyn ServerHost) {
    let all: Vec<(u128, Option<(u128, [f64; 3])>)> = {
        let sessions = SESSIONS.lock().unwrap();
        sessions.iter().flatten().map(|(p, s)| (*p, s.wild)).collect()
    };
    for (uuid, wild) in all {
        let Some(player) = host.player(uuid) else {
            end(host, uuid, None);
            continue;
        };
        let Some((id, home)) = wild else {
            continue;
        };
        let entity = player
            .level(host)
            .and_then(|l| l.entity_by_uuid(host, EntityUuid(id)))
            .filter(|e| e.is_alive(host) == Some(true));
        let near = player.entity().position(host).is_some_and(|at| distance(at, home) <= LEASH);
        let Some(entity) = entity.filter(|_| near) else {
            end(host, uuid, Some("Lawanmu pergi."));
            continue;
        };
        if entity.position(host).is_some_and(|at| distance(at, home) > 1.5) {
            if let Some(mob) = host.mob(entity) {
                mob.move_to(host, home, 1.0);
            }
        }
    }
}
