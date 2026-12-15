//! Short-lived world-space effects: bullet tracers and muzzle smoke.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

pub const MAX_EFFECT_VERTICES: usize = 12_000;

#[derive(Clone, Copy)]
pub struct Tracer {
    pub start: Vec3,
    pub end: Vec3,
    pub age: f32,
    pub life: f32,
}

#[derive(Clone, Copy)]
pub struct Smoke {
    pub position: Vec3,
    pub velocity: Vec3,
    pub age: f32,
    pub life: f32,
    pub size: f32,
}

#[derive(Default)]
pub struct Effects {
    pub tracers: Vec<Tracer>,
    pub smoke: Vec<Smoke>,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct EffectVertex {
    pub position: [f32; 3],
    pub color: [f32; 4],
    pub uv: [f32; 2],
    pub kind: f32,
}

const _: () = assert!(std::mem::size_of::<EffectVertex>() == 40);

impl Effects {
    pub fn step(&mut self, dt: f32) {
        for tracer in &mut self.tracers {
            tracer.age += dt;
        }
        self.tracers.retain(|tracer| tracer.age < tracer.life);

        for puff in &mut self.smoke {
            puff.age += dt;
            puff.position += puff.velocity * dt;
            puff.velocity = puff.velocity * (-2.4 * dt).exp() + Vec3::Y * (0.22 * dt);
        }
        self.smoke.retain(|puff| puff.age < puff.life);
    }

    /// Builds camera-facing quads. The renderer draws them without depth writes.
    pub fn vertices(&self, basis: (Vec3, Vec3, Vec3)) -> Vec<EffectVertex> {
        let (_, right, up) = basis;
        let mut vertices = Vec::new();
        for tracer in &self.tracers {
            let fade = 1.0 - (tracer.age / tracer.life).min(1.0);
            if fade <= 0.0 {
                continue;
            }
            let axis = tracer.end - tracer.start;
            let mut side = axis.cross(right);
            if side.length_squared() < 1e-8 {
                side = right;
            }
            let side = side.normalize() * 0.014;
            push_quad(
                &mut vertices,
                [
                    tracer.start - side,
                    tracer.end - side,
                    tracer.end + side,
                    tracer.start + side,
                ],
                [1.0, 0.72, 0.30, fade],
                0.0,
                [
                    [0.0, 0.0],
                    [1.0, 0.0],
                    [1.0, 1.0],
                    [0.0, 1.0],
                ],
            );
        }
        for puff in &self.smoke {
            let progress = (puff.age / puff.life).min(1.0);
            let alpha = (1.0 - progress).powi(2) * 0.42;
            if alpha <= 0.0 {
                continue;
            }
            let size = puff.size * (1.0 + 2.4 * progress);
            let a = puff.position - right * size - up * size;
            let b = puff.position + right * size - up * size;
            let c = puff.position + right * size + up * size;
            let d = puff.position - right * size + up * size;
            push_quad(
                &mut vertices,
                [a, b, c, d],
                [0.62, 0.64, 0.66, alpha],
                1.0,
                [
                    [0.0, 0.0],
                    [1.0, 0.0],
                    [1.0, 1.0],
                    [0.0, 1.0],
                ],
            );
        }
        vertices
    }
}

fn push_quad(
    out: &mut Vec<EffectVertex>,
    corners: [Vec3; 4],
    color: [f32; 4],
    kind: f32,
    uvs: [[f32; 2]; 4],
) {
    for index in [0, 1, 2, 0, 2, 3] {
        out.push(EffectVertex {
            position: corners[index].to_array(),
            color,
            uv: uvs[index],
            kind,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::vec3;

    #[test]
    fn effects_expire_and_build_billboard_quads() {
        let mut effects = Effects::default();
        effects.tracers.push(Tracer {
            start: vec3(0.0, 1.0, 0.0),
            end: vec3(0.0, 1.0, -4.0),
            age: 0.0,
            life: 0.1,
        });
        effects.smoke.push(Smoke {
            position: vec3(0.0, 1.0, -0.5),
            velocity: Vec3::ZERO,
            age: 0.0,
            life: 0.5,
            size: 0.05,
        });
        let vertices = effects.vertices((
            Vec3::NEG_Z,
            Vec3::X,
            Vec3::Y,
        ));
        assert_eq!(vertices.len(), 12);
        assert!(vertices[0].kind == 0.0);
        assert!(vertices[6].kind == 1.0);

        effects.step(0.2);
        assert_eq!(effects.tracers.len(), 0);
        assert_eq!(effects.smoke.len(), 1);
        effects.step(0.4);
        assert!(effects.smoke.is_empty());
    }
}
