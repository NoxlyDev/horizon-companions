//! The shapes of the tables tools/sample_creature.py writes (model.rs).

pub type Quad = ([[f32; 3]; 4], [f32; 4]);

pub struct Bone {
    /// Index of the parent bone, -1 for a root. Parents come first.
    pub parent: i8,
    pub pivot: [f32; 3],
    pub rest: [f32; 3],
    pub head: bool,
    pub quads: &'static [Quad],
}

/// One bone's samples: rotation (degrees), position (blocks), scale.
pub struct Track {
    pub bone: u8,
    pub frames: &'static [[f32; 9]],
}

pub struct Clip {
    pub length: f32,
    pub tracks: &'static [Track],
}

pub struct Model {
    pub bones: &'static [Bone],
    pub idle: Clip,
    pub walk: Clip,
    pub blink: Clip,
}

pub struct Species {
    pub name: &'static str,
    pub id: &'static str,
    pub filled: &'static str,
    pub sprite: &'static str,
    pub types: &'static str,
    /// HP, attack, defence, special attack, special defence, speed.
    pub base: [i32; 6],
    pub model: Model,
}

/// A stat at a level: it grows straight with the species' base value.
pub fn stat(species: &Species, index: usize, level: i32) -> i32 {
    let value = species.base[index] * (level + 10);
    if index == 0 { value / 50 + level + 8 } else { value / 70 + 3 }
}
