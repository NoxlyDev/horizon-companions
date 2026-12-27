//! A creature's level (an attachment on the entity) and the filled ball's data.

use mod_api::{
    AttachmentCodec, AttachmentError, AttachmentType, AttributeModifier, AttributeOperation,
    Compound, EntityRef, Holder, Identifier, ItemStack, ModifierLifetime, ServerHost, Tag, Text,
};

use crate::data::{self, Species};

pub static LEVEL: AttachmentType<i32> = AttachmentType {
    namespace: "companions",
    name: "level",
    default: || 5,
    codec: Some(AttachmentCodec {
        encode: |level| Ok([("level".into(), Tag::Int(*level))].into()),
        decode: |data: &Compound| match data.get(&"level".into()) {
            Some(Tag::Int(level)) => Ok(*level),
            _ => Err(AttachmentError::Decode),
        },
    }),
    copy_on_death: false,
    sync: false,
};

pub fn max_hp(species: &Species, level: i32) -> f32 {
    data::stat(species, 0, level) as f32
}

/// A wild creature's level, 3 to 15, from its entity id.
pub fn wild_level(id: u32) -> i32 {
    3 + (id.wrapping_mul(2_654_435_761) >> 16) as i32 % 13
}

/// The entity's level, or the one it would have been given.
pub fn level_of(host: &mut dyn ServerHost, entity: EntityRef) -> i32 {
    let saved = LEVEL.get_existing(host, Holder::Entity(entity.id()));
    saved.ok().flatten().unwrap_or_else(|| wild_level(entity.id()))
}

/// The name tag: the name and the level.
pub fn set_name(host: &mut dyn ServerHost, entity: EntityRef, name: &str, level: i32) {
    let _ = entity.set_custom_name(host, Some(Text::literal(format!("{name} Lv.{level}"))));
}

/// Gives the entity its level: name tag, maximum health from the species' stats,
/// and `health` (full when none).
pub fn set_level(
    host: &mut dyn ServerHost,
    entity: EntityRef,
    species: &Species,
    name: &str,
    level: i32,
    health: Option<f32>,
) {
    let _ = LEVEL.set(host, Holder::Entity(entity.id()), level);
    set_name(host, entity, name, level);
    let Some(living) = host.living(entity) else {
        return;
    };
    let max = max_hp(species, level);
    let base = living.attribute_base(host, "minecraft:max_health");
    if let (Some(base), Some(id)) = (base, Identifier::parse("companions:level_hp").ok()) {
        let extra =
            AttributeModifier::new(id, f64::from(max) - base, AttributeOperation::AddValue);
        living.replace_attribute_modifier(
            host,
            "minecraft:max_health",
            extra,
            ModifierLifetime::Permanent,
        );
    }
    living.set_health(host, health.unwrap_or(max).min(max));
}

/// The level and health in a filled ball; none for one without them.
pub fn read_ball(ball: &ItemStack) -> Option<(i32, f32)> {
    let Tag::Compound(data) = ball
        .components()?
        .as_nbt()
        .get(&"minecraft:custom_data".into())?
    else {
        return None;
    };
    match (data.get(&"level".into())?, data.get(&"health".into())?) {
        (Tag::Int(level), Tag::Float(health)) => Some((*level, f32::from_bits(*health))),
        _ => None,
    }
}

/// Writes the level and health into the ball, with a tooltip line.
pub fn write_ball(host: &dyn ServerHost, ball: &mut ItemStack, level: i32, health: f32) {
    let data: Compound = [
        ("level".into(), Tag::Int(level)),
        ("health".into(), Tag::Float(health.to_bits())),
    ]
    .into();
    let patch: Compound = [("minecraft:custom_data".into(), Tag::Compound(data))].into();
    let _ = ball.set_components(patch);
    let line = Text::literal(format!("Lv.{level}  HP {}", health.ceil()));
    let _ = ball.set_display(host, None, &[line]);
}
