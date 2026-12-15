use std::f32::consts::{FRAC_PI_2, TAU};

use glam::{IVec3, Vec2, Vec3, ivec3, vec2, vec3};
use serde::{Deserialize, Serialize};

use crate::{
    camera::{Camera, FOV_Y, Perspective},
    character::{Animation, HandPose, JointTransforms, Motion},
    item::Item,
    voxel::{Block, VoxelWorld},
};

const BODY_MIN: Vec3 = vec3(-0.30, 0.0, -0.30);
const BODY_MAX: Vec3 = vec3(0.30, 1.80, 0.30);
const EYE_HEIGHT: f32 = 1.62;
const EPSILON: Vec3 = Vec3::splat(0.0001);
const MOUSE_SENSITIVITY: f32 = 0.0022;
const PITCH_LIMIT: f32 = FRAC_PI_2 - 0.015;
const SAFE_FALL_DISTANCE: f32 = 3.0;
const FALL_DAMAGE_PER_BLOCK: f32 = 15.0;
const HUNGER_PER_SECOND: f64 = 0.2;

pub const MAX_HEALTH: u8 = 100;
pub const MAX_HUNGER: u8 = 100;

const WALK_SPEED: f32 = 4.5;
const SPRINT_SPEED: f32 = 7.0;
const GROUND_ACCELERATION: f32 = 24.0;
const GROUND_BRAKING: f32 = 32.0;
const AIR_ACCELERATION: f32 = 5.0;
const FLIGHT_SPEED: f32 = 8.0;
const FLIGHT_VERTICAL_SPEED: f32 = 6.0;
const FLIGHT_SPRINT_MULTIPLIER: f32 = 1.8;

#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct Vitals {
    health: u8,
    hunger: f64,
}

impl Vitals {
    pub fn health(self) -> u8 {
        self.health
    }

    pub fn hunger(self) -> u8 {
        self.hunger.ceil() as u8
    }

    pub fn is_dead(self) -> bool {
        self.health == 0
    }
}

impl Default for Vitals {
    fn default() -> Self {
        Self {
            health: MAX_HEALTH,
            hunger: f64::from(MAX_HUNGER),
        }
    }
}

pub struct PlayerView {
    pub camera: Camera,
    pub joints: JointTransforms,
    /// World-space body pose used for the player's shadow, even in first person.
    pub shadow_joints: JointTransforms,
    pub position: Vec3,
    pub first_person: bool,
    pub vitals: Vitals,
    pub held_item: Option<Item>,
    pub held_transform: glam::Mat4,
    pub weapon_transform: glam::Mat4,
    pub fov_y: f32,
}

#[derive(Clone, Copy)]
pub struct Footstep {
    pub surface: Block,
    pub run: f32,
}

#[derive(Clone, Copy, Default)]
pub struct Movement {
    pub direction: Vec2,
    pub sprint: bool,
    pub jump: bool,
    pub ascend: bool,
    pub descend: bool,
}

pub struct Player {
    feet: Vec3,
    previous_feet: Vec3,
    velocity: Vec3,
    yaw: f32,
    pitch: f32,
    grounded: bool,
    fall_peak_y: f32,
    vitals: Vitals,
    admin: bool,
    flying: bool,
    animation: Animation,
}

#[derive(Deserialize, Serialize)]
pub struct PlayerProgress {
    feet: [f32; 3],
    velocity: [f32; 3],
    yaw: f32,
    pitch: f32,
    grounded: bool,
    fall_peak_y: f32,
    vitals: Vitals,
    flying: bool,
}

impl Player {
    pub fn new(feet: Vec3, yaw: f32, pitch: f32) -> Self {
        Self {
            feet,
            previous_feet: feet,
            velocity: Vec3::ZERO,
            yaw,
            pitch,
            grounded: false,
            fall_peak_y: feet.y,
            vitals: Vitals::default(),
            admin: false,
            flying: false,
            animation: Animation::new(vec2(yaw, pitch)),
        }
    }

    pub fn progress(&self) -> PlayerProgress {
        PlayerProgress {
            feet: self.feet.to_array(),
            velocity: self.velocity.to_array(),
            yaw: self.yaw,
            pitch: self.pitch,
            grounded: self.grounded,
            fall_peak_y: self.fall_peak_y,
            vitals: self.vitals,
            flying: self.flying,
        }
    }

    pub fn from_progress(progress: PlayerProgress, admin: bool) -> Option<Self> {
        let feet = Vec3::from_array(progress.feet);
        let velocity = Vec3::from_array(progress.velocity);
        if !feet.is_finite()
            || !velocity.is_finite()
            || !progress.yaw.is_finite()
            || !(-PITCH_LIMIT..=PITCH_LIMIT).contains(&progress.pitch)
            || !progress.fall_peak_y.is_finite()
            || progress.vitals.health > MAX_HEALTH
            || !(0.0..=f64::from(MAX_HUNGER)).contains(&progress.vitals.hunger)
        {
            return None;
        }
        Some(Self {
            velocity,
            grounded: progress.grounded,
            fall_peak_y: progress.fall_peak_y,
            vitals: progress.vitals,
            admin,
            flying: admin && progress.flying,
            ..Self::new(feet, progress.yaw, progress.pitch)
        })
    }

    pub fn view(
        &self,
        world: &VoxelWorld,
        perspective: Perspective,
        interpolation: f32,
        aspect: f32,
        hands: HandPose,
        zoom: f32,
    ) -> PlayerView {
        let feet = self.previous_feet.lerp(self.feet, interpolation);
        let pose = self.animation.sample(interpolation);
        let camera = pose.first_person_camera(feet + Vec3::Y * EYE_HEIGHT, self.yaw, self.pitch);
        let focus = camera.eye - Vec3::Y * (EYE_HEIGHT - 1.23);
        let orbit = match perspective {
            Perspective::Behind => {
                perspective.orbit_camera(world, camera.eye, camera.yaw, camera.pitch)
            }
            _ => perspective.orbit_camera(world, focus, self.yaw, self.pitch),
        };
        let shadow_joints = pose.body(feet, self.yaw, self.pitch, hands);
        let joints = if orbit.is_some() {
            shadow_joints
        } else {
            pose.hands(camera, aspect, hands)
        };
        let first_person = orbit.is_none();
        let weapon_transform =
            pose.weapon_transform(&joints, camera, self.yaw, self.pitch, first_person, hands);
        PlayerView {
            camera: orbit.unwrap_or(camera),
            fov_y: FOV_Y * (1.0 - 0.43 * hands.aim()) / zoom.max(1.0),
            weapon_transform,
            held_item: hands.item,
            held_transform: hands.item_transform(&joints, first_person),
            joints,
            shadow_joints,
            position: self.feet,
            first_person,
            vitals: self.vitals,
        }
    }

    pub fn kick(&mut self, strength: f32) {
        self.animation.kick(strength);
    }

    pub fn aim_camera(&self, interpolation: f32) -> Camera {
        let eye = self.previous_feet.lerp(self.feet, interpolation) + Vec3::Y * EYE_HEIGHT;
        self.animation
            .sample(interpolation)
            .first_person_camera(eye, self.yaw, self.pitch)
    }

    pub fn overlaps_block(&self, cell: IVec3) -> bool {
        let lower = cell.as_vec3();
        let upper = lower + Vec3::ONE;
        (self.feet + BODY_MIN + EPSILON).cmplt(upper).all()
            && (self.feet + BODY_MAX - EPSILON).cmpgt(lower).all()
    }

    pub fn vitals(&self) -> Vitals {
        self.vitals
    }

    pub fn feet(&self) -> Vec3 {
        self.feet
    }

    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    pub fn pitch(&self) -> f32 {
        self.pitch
    }

    pub fn velocity(&self) -> Vec3 {
        self.velocity
    }

    pub fn grounded(&self) -> bool {
        self.grounded
    }

    pub fn die(&mut self) {
        self.vitals.health = 0;
    }

    pub fn set_admin(&mut self, enabled: bool) {
        self.admin = enabled;
        if !enabled && self.flying {
            self.set_flying(false);
        }
        self.fall_peak_y = self.feet.y;
    }

    pub fn toggle_flight(&mut self) {
        if self.admin {
            self.set_flying(!self.flying);
        }
    }

    fn set_flying(&mut self, flying: bool) {
        self.flying = flying;
        self.velocity = Vec3::ZERO;
        self.grounded = false;
        self.fall_peak_y = self.feet.y;
    }

    pub fn return_to(&mut self, feet: Vec3, yaw: f32, pitch: f32) {
        *self = Self {
            vitals: self.vitals,
            admin: self.admin,
            flying: self.flying,
            ..Self::new(feet, yaw, pitch)
        };
        self.reappear();
    }

    pub fn reappear(&mut self) {
        self.animation.reappear();
    }

    pub fn look(&mut self, delta: Vec2, sensitivity: f32) {
        let sensitivity = MOUSE_SENSITIVITY * sensitivity;
        self.yaw = (self.yaw + delta.x * sensitivity).rem_euclid(TAU);
        self.pitch = (self.pitch - delta.y * sensitivity).clamp(-PITCH_LIMIT, PITCH_LIMIT);
    }

    pub fn step(&mut self, world: &VoxelWorld, movement: Movement, dt: f32) -> Option<Footstep> {
        if self.vitals.is_dead() {
            return None;
        }
        if !self.admin {
            self.vitals.hunger = (self.vitals.hunger - HUNGER_PER_SECOND * f64::from(dt)).max(0.0);
        }
        self.previous_feet = self.feet;
        let was_grounded = self.grounded;

        let forward = Camera::horizontal_forward(self.yaw);
        let right = forward.cross(Vec3::Y);
        let direction = right * movement.direction.x + forward * movement.direction.y;
        if self.flying {
            let lift = f32::from(movement.ascend) - f32::from(movement.descend);
            let boost = if movement.sprint {
                FLIGHT_SPRINT_MULTIPLIER
            } else {
                1.0
            };
            self.velocity =
                (direction * FLIGHT_SPEED * boost).with_y(lift * FLIGHT_VERTICAL_SPEED * boost);
        } else {
            let speed = if movement.sprint {
                SPRINT_SPEED
            } else {
                WALK_SPEED
            };
            let target_horizontal = direction * speed;
            let acceleration = match (self.grounded, movement.direction == Vec2::ZERO) {
                (true, false) => GROUND_ACCELERATION,
                (true, true) => GROUND_BRAKING,
                (false, false) => AIR_ACCELERATION,
                (false, true) => 0.0,
            };
            self.velocity = self
                .velocity
                .move_towards(target_horizontal.with_y(self.velocity.y), acceleration * dt);
        }

        for axis in [0, 2] {
            if self
                .move_axis(world, axis, self.velocity[axis] * dt)
                .is_some()
            {
                self.velocity[axis] = 0.0;
            }
        }

        if !self.flying {
            if self.grounded && movement.jump {
                self.velocity.y = 7.9;
            }
            self.velocity.y = (self.velocity.y - 23.0 * dt).max(-26.0);
        }
        let vertical_speed = self.velocity.y;
        let contact = self.move_axis(world, 1, vertical_speed * dt);
        let ground = contact.filter(|_| vertical_speed < 0.0 && !self.flying);
        self.grounded = ground.is_some();
        if contact.is_some() {
            self.velocity.y = 0.0;
        }

        if self.grounded {
            if !self.admin && !was_grounded {
                let excess = self.fall_peak_y - self.feet.y - SAFE_FALL_DISTANCE;
                if excess > 0.0 {
                    let damage = (excess * FALL_DAMAGE_PER_BLOCK).ceil() as u8;
                    self.vitals.health = self.vitals.health.saturating_sub(damage);
                }
            }
            self.fall_peak_y = self.feet.y;
        } else {
            self.fall_peak_y = self.fall_peak_y.max(self.feet.y);
        }

        let travel = (self.feet - self.previous_feet).with_y(0.0);
        let speed = travel.length() / dt;
        let run = ((speed - WALK_SPEED) / (SPRINT_SPEED - WALK_SPEED)).clamp(0.0, 1.0);
        let footfall = self.animation.step(
            Motion {
                aim: vec2(self.yaw, self.pitch),
                travel,
                stride: (speed / WALK_SPEED).clamp(0.0, 1.0),
                run,
                vertical_speed: self.velocity.y,
                grounded: self.grounded,
                flying: self.flying,
                landing_speed: if self.grounded && !was_grounded {
                    -vertical_speed
                } else {
                    0.0
                },
            },
            dt,
        );

        let contact = ground.filter(|_| footfall)?;
        let surface = match world.get(self.feet.floor().as_ivec3() - IVec3::Y) {
            Block::Air => contact, // The player can still be supported at the edge of a block.
            surface => surface,
        };
        Some(Footstep { surface, run })
    }

    // Each axis moves less than one block per fixed simulation step. Resolve contacts
    // along the movement axis so the player can still slide parallel to a wall.
    fn move_axis(&mut self, world: &VoxelWorld, axis: usize, distance: f32) -> Option<Block> {
        if distance == 0.0 {
            return None;
        }
        self.feet[axis] += distance;
        let lower = (self.feet + BODY_MIN + EPSILON).floor().as_ivec3();
        let upper = (self.feet + BODY_MAX - EPSILON).floor().as_ivec3();
        let mut contact = None;

        for z in lower.z..=upper.z {
            for y in lower.y..=upper.y {
                for x in lower.x..=upper.x {
                    let cell = ivec3(x, y, z);
                    let block = world.get(cell);
                    if block == Block::Air {
                        continue;
                    }
                    contact.get_or_insert(block);
                    let edge = cell[axis] as f32;
                    if distance > 0.0 {
                        self.feet[axis] = self.feet[axis].min(edge - BODY_MAX[axis]);
                    } else {
                        self.feet[axis] = self.feet[axis].max(edge + 1.0 - BODY_MIN[axis]);
                    }
                }
            }
        }
        contact
    }

    pub fn fell_below(&self, height: f32) -> bool {
        self.feet.y < height
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::Block;

    #[test]
    fn fall_damage_is_applied_once_on_landing_beyond_three_blocks() {
        let mut world = VoxelWorld::new(ivec3(3, 16, 3));
        world.set(ivec3(1, 0, 1), Block::Stone);

        for (height, expected_health) in [(3.0, 100), (3.1, 98), (4.0, 85), (11.0, 0)] {
            let mut player = Player::new(vec3(1.5, 1.0 + height, 1.5), 0.0, 0.0);
            for _ in 0..240 {
                player.step(&world, Movement::default(), 1.0 / 120.0);
                if !player.grounded {
                    assert_eq!(player.vitals().health(), MAX_HEALTH);
                }
            }
            assert!(player.grounded);
            assert_eq!(player.vitals().health(), expected_health);
        }
    }

    #[test]
    fn hunger_stops_at_zero_without_costing_health() {
        let mut world = VoxelWorld::new(ivec3(1, 3, 1));
        world.set(ivec3(0, 0, 0), Block::Stone);
        let mut player = Player::new(vec3(0.5, 1.0, 0.5), 0.0, 0.0);

        player.vitals.hunger = 0.001;
        player.step(&world, Movement::default(), 1.0 / 120.0);

        assert_eq!(player.vitals.hunger, 0.0);
        assert_eq!(player.vitals().health(), MAX_HEALTH);
    }

    #[test]
    fn footsteps_use_ground_contact_and_follow_the_gait() {
        let mut world = VoxelWorld::new(ivec3(2, 8, 40));
        for z in 0..40 {
            world.set(ivec3(0, 0, z), Block::Gravel);
        }
        let dt = 1.0 / 120.0;
        let mut counts = [0; 2];
        for (index, sprint) in [false, true].into_iter().enumerate() {
            let forward = Movement {
                direction: Vec2::Y,
                sprint,
                ..Movement::default()
            };
            // The player's center is over air, but the body remains supported by gravel.
            let mut player = Player::new(vec3(1.1, 1.0, 36.5), 0.0, 0.0);
            for _ in 0..120 {
                assert!(player.step(&world, Movement::default(), dt).is_none());
            }
            for _ in 0..240 {
                if let Some(step) = player.step(&world, forward, dt) {
                    assert!(step.surface == Block::Gravel);
                    assert!(player.grounded);
                    counts[index] += 1;
                }
            }
            for tick in 0..45 {
                assert!(
                    player
                        .step(
                            &world,
                            Movement {
                                jump: tick == 0,
                                ..forward
                            },
                            dt
                        )
                        .is_none()
                );
                assert!(!player.grounded);
            }
        }
        assert!(counts[0] > 0);
        assert!(counts[1] > counts[0]);
    }

    #[test]
    fn admin_flight_hovers_respects_collisions_and_stops_with_admin_mode() {
        let mut world = VoxelWorld::new(ivec3(1, 8, 1));
        world.set(ivec3(0, 5, 0), Block::Stone);
        let mut player = Player::new(vec3(0.5, 1.0, 0.5), 0.0, 0.0);
        let dt = 1.0 / 120.0;
        let up = Movement {
            ascend: true,
            ..Movement::default()
        };

        player.toggle_flight();
        player.step(&world, up, dt);
        assert!(player.feet.y < 1.0);

        player.set_admin(true);
        player.toggle_flight();
        for _ in 0..120 {
            assert!(player.step(&world, up, dt).is_none());
        }
        let ceiling = 5.0 - BODY_MAX.y;
        assert!((player.feet.y - ceiling).abs() < 0.001);
        player.step(&world, Movement::default(), dt);
        assert!((player.feet.y - ceiling).abs() < 0.001);

        let down = Movement {
            descend: true,
            ..Movement::default()
        };
        for _ in 0..12 {
            player.step(&world, down, dt);
        }
        assert!((player.feet.y - (ceiling - 0.6)).abs() < 0.001);

        let slow = player.feet;
        for _ in 0..12 {
            player.step(&world, Movement::default(), dt);
        }
        let hovered = player.feet;
        for _ in 0..12 {
            player.step(
                &world,
                Movement {
                    sprint: true,
                    ..Movement::default()
                },
                dt,
            );
        }
        assert!((player.feet - slow).length() < 1e-4);
        assert!((player.feet - hovered).length() < 1e-4);
        let boosted = player.feet;
        for _ in 0..12 {
            player.step(
                &world,
                Movement {
                    direction: Vec2::Y,
                    sprint: true,
                    ..Movement::default()
                },
                dt,
            );
        }
        assert!((player.feet - boosted).length() > 0.5);

        player.toggle_flight();
        player.step(&world, Movement::default(), dt);
        assert!(player.velocity.y < 0.0);
        player.toggle_flight();
        player.set_admin(false);
        player.step(&world, up, dt);
        assert!(player.velocity.y < 0.0);
    }
}
