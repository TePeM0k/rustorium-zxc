use std::f32::consts::PI;

use glam::{ivec3, Mat4, Vec3};

use crate::voxel::VoxelWorld;

pub const FOV_Y: f32 = 68.0_f32.to_radians();

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Perspective {
    #[default]
    FirstPerson,
    Behind,
    Front,
}

impl Perspective {
    pub fn next(self) -> Self {
        match self {
            Self::FirstPerson => Self::Behind,
            Self::Behind => Self::Front,
            Self::Front => Self::FirstPerson,
        }
    }

    pub fn orbit_camera(
        self,
        world: &VoxelWorld,
        focus: Vec3,
        yaw: f32,
        pitch: f32,
    ) -> Option<Camera> {
        let (yaw, pitch) = match self {
            Self::FirstPerson => return None,
            Self::Behind => (yaw, pitch),
            Self::Front => (yaw + PI, -pitch.clamp(-1.12, 1.12)),
        };
        let mut camera = Camera {
            eye: focus,
            yaw,
            pitch,
            roll: 0.0,
        };
        let backwards = -camera.basis().0;
        let distance = camera_clearance(world, focus, backwards, 3.15);
        if distance < 0.60 {
            return None;
        }
        camera.eye += backwards * distance;
        Some(camera)
    }
}

#[derive(Clone, Copy)]
pub struct Camera {
    pub eye: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
}

impl Camera {
    pub fn horizontal_forward(yaw: f32) -> Vec3 {
        let (sin_yaw, cos_yaw) = yaw.sin_cos();
        Vec3::new(sin_yaw, 0.0, -cos_yaw)
    }

    pub fn basis(self) -> (Vec3, Vec3, Vec3) {
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        let forward = Self::horizontal_forward(self.yaw) * cos_pitch + Vec3::Y * sin_pitch;
        let right = Self::horizontal_forward(self.yaw).cross(Vec3::Y);
        let up = right.cross(forward);
        let (sin_roll, cos_roll) = self.roll.sin_cos();
        (
            forward,
            right * cos_roll + up * sin_roll,
            up * cos_roll - right * sin_roll,
        )
    }

    pub fn view_projection_fov(self, aspect: f32, fov_y: f32) -> Mat4 {
        let (forward, _, up) = self.basis();
        Mat4::perspective_rh(fov_y, aspect, 0.05, 180.0) * Mat4::look_to_rh(self.eye, forward, up)
    }
}

fn camera_clearance(world: &VoxelWorld, focus: Vec3, direction: Vec3, mut distance: f32) -> f32 {
    // Expand the blocks so the camera's near plane stays clear of their edges.
    let margin = Vec3::splat(0.16);
    let end = focus + direction * distance;
    let min = (focus.min(end) - margin).floor().as_ivec3();
    let max = (focus.max(end) + margin).floor().as_ivec3();
    for z in min.z..=max.z {
        for y in min.y..=max.y {
            for x in min.x..=max.x {
                let cell = ivec3(x, y, z);
                if world.is_solid(cell) {
                    let lower = cell.as_vec3() - focus - margin;
                    let upper = cell.as_vec3() + Vec3::ONE - focus + margin;
                    if let Some(entry) = occlusion_distance(direction, lower, upper, distance) {
                        distance = entry;
                    }
                }
            }
        }
    }
    distance
}

fn occlusion_distance(direction: Vec3, lower: Vec3, upper: Vec3, mut exit: f32) -> Option<f32> {
    let mut entry: f32 = 0.0;
    for axis in 0..3 {
        if direction[axis].abs() < 1e-6 {
            if lower[axis] > 0.0 || upper[axis] < 0.0 {
                return None;
            }
        } else {
            let a = lower[axis] / direction[axis];
            let b = upper[axis] / direction[axis];
            entry = entry.max(a.min(b));
            exit = exit.min(a.max(b));
        }
    }
    (entry <= exit).then_some(entry)
}
