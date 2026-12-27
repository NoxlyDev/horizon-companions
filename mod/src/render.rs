//! Draws a species' bone tree, posed from its baked animations.

use mod_api::{BlockEntityDrawContext, EntityRenderState, EntityRenderer};

use crate::data::{Clip, Species};

const REST: [f32; 9] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
const MAX_BONES: usize = 96;

/// Blends `clip` at `time` seconds into `pose` by `weight`.
fn apply(pose: &mut [[f32; 9]], clip: &Clip, time: f32, weight: f32) {
    if weight <= 0.0 {
        return;
    }
    let at = (time / clip.length).rem_euclid(1.0);
    for track in clip.tracks {
        let last = track.frames.len() - 1;
        let frame = at * last as f32;
        let i = (frame as usize).min(last - 1);
        let (a, b, t) = (&track.frames[i], &track.frames[i + 1], frame - i as f32);
        let out = &mut pose[track.bone as usize];
        for k in 0..9 {
            let value = a[k] + (b[k] - a[k]) * t;
            out[k] += (value - out[k]) * weight;
        }
    }
}

pub struct Renderer(pub &'static Species);

impl Renderer {
    fn bone(
        &self,
        draw: &mut dyn BlockEntityDrawContext,
        pose: &[[f32; 9]],
        index: usize,
        tint: u32,
    ) {
        let bones = self.0.model.bones;
        let bone = &bones[index];
        let p = &pose[index];
        // A bone scaled away hides its children too.
        if p[6].abs() + p[7].abs() + p[8].abs() < 0.01 {
            return;
        }
        draw.push();
        draw.translate([p[3], p[4], p[5]]);
        // The last turn given is the first a corner sees: X, then Y, then Z.
        for (axis, k) in [([0.0, 0.0, 1.0], 2), ([0.0, 1.0, 0.0], 1), ([1.0, 0.0, 0.0], 0)] {
            let angle = bone.rest[k] + p[k];
            if angle != 0.0 {
                draw.rotate_about(axis, angle, bone.pivot);
            }
        }
        if p[6] != 1.0 || p[7] != 1.0 || p[8] != 1.0 {
            draw.translate(bone.pivot);
            draw.scale([p[6], p[7], p[8]]);
            draw.translate(bone.pivot.map(|v| -v));
        }
        for (corners, uv) in bone.quads {
            draw.quad(self.0.sprite, *corners, *uv, tint);
        }
        for child in index + 1..bones.len() {
            if bones[child].parent == index as i8 {
                self.bone(draw, pose, child, tint);
            }
        }
        draw.pop();
    }
}

impl EntityRenderer for Renderer {
    fn submit(
        &self,
        entity: &EntityRenderState,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String> {
        let Some(living) = entity.living.as_ref() else {
            return Ok(());
        };
        let model = &self.0.model;
        let mut pose = [REST; MAX_BONES];
        let seconds = entity.age / 20.0;
        let walking = (living.walk_animation_speed * 3.0).clamp(0.0, 1.0);
        apply(&mut pose, &model.idle, seconds, 1.0);
        // The stride follows the distance walked, so feet don't slide.
        apply(&mut pose, &model.walk, living.walk_animation_pos * 0.1, walking);
        // A blink every four seconds, out of step between creatures.
        let blink = (seconds + entity.id as f32 * 0.7).rem_euclid(4.0);
        if blink < model.blink.length {
            apply(&mut pose, &model.blink, blink, 1.0);
        }
        for (i, bone) in model.bones.iter().enumerate() {
            if bone.head {
                pose[i][0] -= living.x_rot;
                pose[i][1] -= living.y_rot;
            }
        }
        // The models face north (-Z); the pose starts unturned at the feet.
        draw.rotate_about([0.0, 1.0, 0.0], 180.0 - living.body_rot, [0.0; 3]);
        draw.scale([living.scale; 3]);
        let tint = if living.has_red_overlay { 0xFF8080 } else { 0xFFFFFF };
        for (i, bone) in model.bones.iter().enumerate() {
            if bone.parent < 0 {
                self.bone(draw, &pose, i, tint);
            }
        }
        Ok(())
    }
}
