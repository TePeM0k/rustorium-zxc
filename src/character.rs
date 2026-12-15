use std::f32::consts::{PI, TAU};

use glam::{Mat4, Quat, Vec2, Vec3, vec2, vec3};

use crate::{camera::Camera, item::Item};

#[derive(Clone, Copy)]
pub enum Joint {
    Hips,
    Chest,
    Head,
    LeftThigh,
    LeftShin,
    LeftFoot,
    RightThigh,
    RightShin,
    RightFoot,
    LeftSleeve,
    LeftForearm,
    RightSleeve,
    RightForearm,
}

impl Joint {
    pub const COUNT: usize = Self::RightForearm as usize + 1;
    pub const LEGS: [[Self; 3]; 2] = [
        [Self::LeftThigh, Self::LeftShin, Self::LeftFoot],
        [Self::RightThigh, Self::RightShin, Self::RightFoot],
    ];
    pub const ARMS: [[Self; 2]; 2] = [
        [Self::LeftSleeve, Self::LeftForearm],
        [Self::RightSleeve, Self::RightForearm],
    ];
}

pub type JointTransforms = [Mat4; Joint::COUNT];

pub const THIGH_LENGTH: f32 = 0.366;
pub const SHIN_LENGTH: f32 = 0.357;
pub const SLEEVE_LENGTH: f32 = 0.265;
pub const FOREARM_LENGTH: f32 = 0.300;
const STRIKE_TIME: f32 = 0.29;
const RIFLE_RIGHT_GRIP: Vec3 = vec3(0.0, -0.085, 0.015);
const RIFLE_LEFT_GRIP: Vec3 = vec3(0.0, -0.072, -0.278);
const RIFLE_LEFT_GRIP_BODY: Vec3 = vec3(0.0, -0.072, -0.115);

#[derive(Default)]
pub struct HandAnimation {
    item: Option<Item>,
    lowered: f32,
    strike_remaining: f32,
    strength: f32,
    aim: f32,
}

impl HandAnimation {
    pub fn step(&mut self, held: Option<Item>, aiming: bool, dt: f32) {
        self.strike_remaining = (self.strike_remaining - dt).max(0.0);
        if self.item != held {
            self.lowered = (self.lowered + dt / 0.10).min(1.0);
            if self.lowered == 1.0 {
                self.item = held;
            }
        } else {
            self.lowered = (self.lowered - dt / 0.18).max(0.0);
        }
        let aiming = aiming && held.is_some_and(Item::is_rifle);
        let target = f32::from(u8::from(aiming));
        let rate = if target > self.aim {
            dt / 0.11
        } else {
            dt / 0.16
        };
        self.aim = move_towards(self.aim, target, rate);
    }

    pub fn ready(&self) -> bool {
        self.strike_remaining == 0.0
    }

    pub fn strike(&mut self, strength: f32) {
        self.strength = strength;
        self.strike_remaining = STRIKE_TIME;
    }

    pub fn aim(&self) -> f32 {
        self.aim
    }

    pub fn release_aim(&mut self) {
        self.aim = 0.0;
    }

    pub fn pose(&self) -> HandPose {
        let time = 1.0 - self.strike_remaining / STRIKE_TIME;
        let extension = if time < 0.32 {
            ease(time / 0.32)
        } else {
            ease((1.0 - time) / 0.68)
        };
        HandPose {
            item: self.item,
            lowered: ease(self.lowered),
            extension: extension * self.strength,
            aim: ease(self.aim),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct HandPose {
    pub item: Option<Item>,
    lowered: f32,
    extension: f32,
    aim: f32,
}

impl HandPose {
    pub fn aim(self) -> f32 {
        self.aim
    }

    pub fn item_transform(self, joints: &JointTransforms, first_person: bool) -> Mat4 {
        let size = if first_person { 0.24 } else { 0.25 };
        joints[Joint::RightForearm as usize]
            * Mat4::from_translation(vec3(-0.025, -0.33, -0.035))
            * rotation(0.16, 0.50, 0.19)
            * Mat4::from_scale(Vec3::splat(size))
            * Mat4::from_translation(Vec3::splat(-0.5))
    }
}

fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

pub struct Motion {
    pub aim: Vec2,
    pub travel: Vec3,
    pub stride: f32,
    pub run: f32,
    pub vertical_speed: f32,
    pub grounded: bool,
    pub flying: bool,
    pub landing_speed: f32,
}

pub struct Animation {
    previous: Pose,
    current: Pose,
    last_aim: Vec2,
    last_velocity: Vec3,
    landing_velocity: f32,
}

impl Animation {
    pub fn new(aim: Vec2) -> Self {
        let initial = Pose {
            body_yaw: aim.x,
            ..Pose::default()
        };
        Self {
            previous: initial,
            current: initial,
            last_aim: aim,
            last_velocity: Vec3::ZERO,
            landing_velocity: 0.0,
        }
    }

    pub fn reappear(&mut self) {
        self.current.reappear = 1.0;
        self.previous = self.current;
    }

    pub fn step(&mut self, motion: Motion, dt: f32) -> bool {
        self.previous = self.current;
        let pose = &mut self.current;
        let forward = Camera::horizontal_forward(motion.aim.x);
        let right = forward.cross(Vec3::Y);
        let local = |vector: Vec3| vec2(vector.dot(right), vector.dot(forward));
        let velocity = motion.travel / dt;
        let acceleration = (velocity - self.last_velocity) / dt;
        self.last_velocity = velocity;
        let turn = vec2(
            angle_between(self.last_aim.x, motion.aim.x),
            motion.aim.y - self.last_aim.y,
        );
        self.last_aim = motion.aim;
        let blend = |rate: f32| 1.0 - (-rate * dt).exp();

        pose.lean = pose.lean.lerp(
            (local(acceleration) / 28.0).clamp_length_max(1.0),
            blend(9.0),
        );
        pose.look_sway = pose
            .look_sway
            .lerp((turn / dt * 0.04).clamp_length_max(0.24), blend(13.0));
        let direction = local(velocity).normalize_or_zero();
        pose.direction = pose.direction.lerp(direction * motion.stride, blend(14.0));
        pose.body_yaw +=
            angle_between(pose.body_yaw, motion.aim.x + pose.direction.x * 0.68) * blend(10.0);
        pose.body_yaw = pose.body_yaw.rem_euclid(TAU);

        let on_ground = u8::from(motion.grounded) as f32;
        pose.stride = mix(pose.stride, motion.stride * on_ground, blend(14.0));
        pose.run = mix(pose.run, motion.run, blend(10.0));
        pose.air = mix(pose.air, 1.0 - on_ground, blend(13.0));
        pose.flight = mix(pose.flight, f32::from(motion.flying), blend(12.0));
        pose.vertical = mix(
            pose.vertical,
            (motion.vertical_speed / 8.0).clamp(-1.0, 1.0),
            blend(14.0),
        );
        pose.gait =
            (pose.gait + motion.travel.length() * on_ground / mix(2.45, 3.18, pose.run)).fract();
        pose.breath = (pose.breath + 0.32 * dt).fract();
        pose.reappear *= 1.0 - blend(10.0);

        // A critically damped spring absorbs the landing, with impulse set by fall speed.
        self.landing_velocity += ((motion.landing_speed - 1.8) / 7.0).clamp(0.0, 1.0) * 46.0;
        let decay = (-18.0 * dt).exp();
        let change = (self.landing_velocity + 18.0 * pose.landing) * dt;
        pose.landing = (pose.landing + change) * decay;
        self.landing_velocity = (self.landing_velocity - 18.0 * change) * decay;

        // The two feet begin their contact phases half a cycle apart.
        (pose.gait < 0.5) != (self.previous.gait < 0.5)
    }

    pub fn sample(&self, t: f32) -> Pose {
        let a = self.previous;
        let b = self.current;
        let phase = |from: f32, to: f32| (from + (to - from).rem_euclid(1.0) * t).fract();
        Pose {
            gait: phase(a.gait, b.gait),
            breath: phase(a.breath, b.breath),
            body_yaw: a.body_yaw + angle_between(a.body_yaw, b.body_yaw) * t,
            stride: mix(a.stride, b.stride, t),
            run: mix(a.run, b.run, t),
            air: mix(a.air, b.air, t),
            flight: mix(a.flight, b.flight, t),
            vertical: mix(a.vertical, b.vertical, t),
            landing: mix(a.landing, b.landing, t).min(1.0),
            reappear: mix(a.reappear, b.reappear, t),
            direction: a.direction.lerp(b.direction, t),
            lean: a.lean.lerp(b.lean, t),
            look_sway: a.look_sway.lerp(b.look_sway, t),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Pose {
    gait: f32,
    breath: f32,
    body_yaw: f32,
    stride: f32,
    run: f32,
    air: f32,
    flight: f32,
    vertical: f32,
    landing: f32,
    reappear: f32,
    direction: Vec2,
    lean: Vec2,
    look_sway: Vec2,
}

impl Pose {
    pub fn first_person_camera(self, eye: Vec3, yaw: f32, pitch: f32) -> Camera {
        let cycle = self.gait * TAU;
        let footfall = (2.0 * cycle).cos();
        let forward = Camera::horizontal_forward(yaw);
        let right = forward.cross(Vec3::Y);
        let lateral = cycle.sin() * mix(0.011, 0.021, self.run) * self.stride;
        let height = -footfall * mix(0.012, 0.020, self.run) * self.stride
            + (self.breath * TAU).sin() * 0.002 * (1.0 - self.stride)
            + (self.breath * (2.0 * TAU)).sin() * 0.014 * self.flight
            - self.landing * 0.061
            + self.vertical * 0.012;
        let pitch_offset =
            -footfall * 0.003 * self.stride - self.lean.y * 0.012 - self.landing * 0.032
                + self.vertical * 0.012;
        Camera {
            eye: eye + right * lateral + Vec3::Y * height - forward * (self.lean.y * 0.010),
            yaw,
            pitch: (pitch + pitch_offset).clamp(-1.56, 1.56),
            roll: cycle.sin() * 0.008 * self.stride
                - self.lean.x * 0.018
                - self.direction.x * (0.010 + 0.024 * self.flight),
        }
    }

    pub fn body(self, feet: Vec3, yaw: f32, pitch: f32, hands: HandPose) -> JointTransforms {
        let mut joints = [Mat4::IDENTITY; Joint::COUNT];
        let aim_yaw = angle_between(self.body_yaw, yaw);
        let travel = Vec2::from_angle(-aim_yaw)
            .rotate(self.direction)
            .normalize_or_zero();
        let cycle = self.gait * TAU;
        let breath = (self.breath * TAU).sin() * (1.0 - self.stride);
        let hover = (self.breath * (2.0 * TAU)).sin();
        let hip_height = 0.797
            - self.stride * (0.030 + (2.0 * cycle).cos() * 0.016)
            - self.landing * 0.098
            - self.air * 0.029
            - self.reappear * 0.065
            + self.flight * (0.055 + hover * 0.039);
        let hips = Mat4::from_translation(feet + vec3(0.0, hip_height, 0.0))
            * Mat4::from_rotation_y(-self.body_yaw);
        let ground_pitch = -travel.y * self.stride * mix(0.09, 0.24, self.run)
            - self.landing * 0.17
            - self.reappear * 0.11
            + self.vertical * 0.08
            + breath * 0.014;
        let chest_pitch = mix(
            ground_pitch,
            -0.09 - self.direction.y * 0.50 - self.vertical * 0.11 + hover * 0.043,
            self.flight,
        );
        let chest_roll = mix(
            -travel.x * self.stride * 0.12 + cycle.sin() * self.stride * 0.028,
            -self.direction.x * 0.29,
            self.flight,
        );
        let chest_twist =
            cycle.cos() * self.stride * mix(0.075, 0.14, self.run) + hands.extension * 0.24;
        let chest = hips * rotation(chest_pitch, chest_twist, chest_roll);
        joints[Joint::Hips as usize] = hips;
        joints[Joint::Chest as usize] = chest;
        let rifle = hands.item.is_some_and(Item::is_rifle);
        let weapon = rifle_pose(
            &self,
            hands.aim,
            hands.lowered,
            false,
            -aim_yaw,
            pitch,
        );
        joints[Joint::Head as usize] = chest
            * Mat4::from_translation(vec3(0.0, 0.552, 0.0))
            * rotation(
                (pitch * 0.72 - chest_pitch * 0.62).clamp(-1.03, 1.03),
                -aim_yaw.clamp(-1.25, 1.25) - chest_twist,
                -chest_roll * 0.7,
            );

        for (index, side) in [-1.0, 1.0].into_iter().enumerate() {
            let [thigh, shin, foot] = Joint::LEGS[index].map(|joint| joint as usize);
            let hip = vec3(side * 0.110, 0.0, 0.0);
            let phase = (self.gait + index as f32 * 0.5).fract();
            let contact = mix(0.57, 0.40, self.run);
            let (step, lift) = if phase < contact {
                (1.0 - 2.0 * phase / contact, 0.0)
            } else {
                let swing = (phase - contact) / (1.0 - contact);
                (-((swing * PI).cos()), (swing * PI).sin().powi(2))
            };
            let offset = step * self.stride * mix(0.332, 0.444, self.run);
            let lift = lift * self.stride * mix(0.123, 0.237, self.run);
            let ground_ankle = vec3(
                hip.x + travel.x * offset,
                0.095 - hip_height + lift,
                -travel.y * offset,
            );
            let rise = self.vertical.max(0.0);
            let fall = (-self.vertical).max(0.0);
            let air_ankle = vec3(
                side * (0.132 + fall * 0.025),
                -0.60 + rise * (0.13 + side * 0.07) + fall * 0.018,
                0.075 - side * (0.110 + rise * 0.045),
            );
            let flight_ankle = vec3(
                side * 0.153,
                -0.64 + side * 0.034 + hover * 0.031,
                0.11 + self.direction.y * 0.18 + side * 0.047,
            );
            let target = ground_ankle
                .lerp(air_ankle, self.air)
                .lerp(flight_ankle, self.flight);
            let (knee, ankle) = solve_leg(hip, target);
            joints[thigh] = hips * limb(hip, knee - hip);
            joints[shin] = hips * limb(knee, ankle - knee);
            joints[foot] = hips
                * Mat4::from_translation(ankle)
                * rotation(
                    -lift * 1.4 - self.air * 0.18 - self.flight * 0.29,
                    -side * 0.08,
                    0.0,
                );

            let [sleeve, forearm] = Joint::ARMS[index].map(|joint| joint as usize);
            if rifle {
                let target = weapon.transform_point3(if side > 0.0 {
                    RIFLE_RIGHT_GRIP
                } else {
                    RIFLE_LEFT_GRIP_BODY
                });
                let shoulder = vec3(side * 0.200, 0.430, -0.050);
                let (elbow, hand) =
                    solve_arm(shoulder, target, vec3(side * 0.62, -1.0, 0.16));
                joints[sleeve] = chest * limb(shoulder, elbow - shoulder);
                joints[forearm] = chest * limb(elbow, hand - elbow);
                continue;
            }
            let opposite_foot = -(phase * TAU).cos();
            let arm_swing = opposite_foot
                * self.stride
                * mix(0.46, 0.86, self.run)
                * mix(0.48, 1.0, travel.y.abs());
            let (strike, holding, lowered) = if side > 0.0 {
                (
                    hands.extension,
                    f32::from(hands.item.is_some()),
                    hands.lowered,
                )
            } else {
                (0.0, 0.0, 0.0)
            };
            let arm_pitch = arm_swing * (1.0 - holding * 0.65) + holding * 0.54;
            let arm_motion = (rise * 0.68 + fall * 0.29 + self.landing * 0.27 + breath * 0.026)
                * (1.0 - self.flight);
            let arm_pitch = mix(
                arm_pitch,
                -0.25 - self.direction.y * 0.21 + holding * 0.62 + hover * 0.074,
                self.flight,
            );
            let arm_roll = mix(
                0.10 + self.air * (0.20 + fall * 0.42),
                0.68 + hover * 0.11 - holding * 0.29,
                self.flight,
            );
            joints[sleeve] = chest
                * Mat4::from_translation(vec3(side * 0.268, 0.450, 0.0))
                * rotation(
                    mix(arm_pitch, 1.40 + pitch * 0.55, strike) + arm_motion - lowered * 0.55,
                    strike * 0.17,
                    side * arm_roll,
                );
            joints[forearm] = joints[sleeve]
                * Mat4::from_translation(Vec3::NEG_Y * SLEEVE_LENGTH)
                * Mat4::from_rotation_x(
                    0.13 + holding * 0.47 * (1.0 - strike)
                        + self.run * self.stride * 0.54
                        + rise * 0.55
                        + self.landing * 0.24
                        + self.flight * 0.18,
                );
        }
        joints
    }

    pub fn hands(self, camera: Camera, aspect: f32, hands: HandPose) -> JointTransforms {
        let mut joints = [Mat4::IDENTITY; Joint::COUNT];
        let (forward, right, up) = camera.basis();
        let camera_space = Mat4::from_cols(
            right.extend(0.0),
            up.extend(0.0),
            (-forward).extend(0.0),
            camera.eye.extend(1.0),
        );
        let cycle = self.gait * TAU;
        let breath = (self.breath * TAU).sin() * (1.0 - self.stride);
        let hover = (self.breath * (2.0 * TAU)).sin() * self.flight;
        let rise = self.vertical.max(0.0);
        let fall = (-self.vertical).max(0.0);
        let rifle = hands.item.is_some_and(Item::is_rifle);
        let weapon = rifle_pose(&self, hands.aim, hands.lowered, true, 0.0, 0.0);
        for (index, side) in [-1.0, 1.0].into_iter().enumerate() {
            let [sleeve, forearm] = Joint::ARMS[index].map(|joint| joint as usize);
            if rifle {
                let target = weapon.transform_point3(if side > 0.0 {
                    RIFLE_RIGHT_GRIP
                } else {
                    RIFLE_LEFT_GRIP
                });
                let shoulder = vec3(
                    side * (0.236 - self.look_sway.x * 0.03),
                    -0.405 + breath * 0.004 - self.landing * 0.022 - hands.lowered * 0.16,
                    -0.175,
                );
                let (elbow, hand) =
                    solve_arm(shoulder, target, vec3(side * 0.62, -1.0, 0.12));
                joints[sleeve] = camera_space * limb(shoulder, elbow - shoulder);
                joints[forearm] = camera_space * limb(elbow, hand - elbow);
                continue;
            }
            let swing = side * cycle.cos() * self.stride;
            let strike = if side > 0.0 { hands.extension } else { 0.0 };
            let lowered = if side > 0.0 { hands.lowered } else { 0.0 };
            let shoulder = vec3(
                side * ((aspect * 0.236).clamp(0.14, 0.68) + fall * 0.022 + self.flight * 0.062)
                    - self.look_sway.x * 0.18
                    - self.lean.x * 0.024
                    - (aspect * 0.135).clamp(0.12, 0.39) * strike,
                -0.425 + swing * 0.012 + breath * 0.005 - self.look_sway.y * 0.11 + rise * 0.033
                    - fall * 0.046
                    - self.landing * 0.046
                    - self.reappear * 0.104
                    + hover * 0.023
                    + 0.19 * strike
                    - 0.47 * lowered,
                -0.145 - swing * mix(0.038, 0.075, self.run) + self.lean.y * 0.028 - 0.31 * strike,
            );
            let upper = vec3(
                side * (0.10 + 0.20 * self.flight) - 0.30 * strike,
                0.10 + swing * 0.15 + rise * 0.18 + 0.13 * strike,
                -1.0,
            )
            .normalize();
            let elbow = shoulder + upper * SLEEVE_LENGTH;
            let lower = vec3(
                -side * (0.32 + self.run * self.stride * 0.15 - self.flight * 0.20)
                    - self.look_sway.x * 0.3,
                0.47 - 0.34 * strike
                    + swing * mix(0.19, 0.37, self.run)
                    + rise * 0.29
                    + fall * 0.13
                    - self.look_sway.y * 0.41
                    - self.landing * 0.18,
                -1.0,
            );
            joints[sleeve] = camera_space * limb(shoulder, upper);
            joints[forearm] = camera_space * limb(elbow, lower);
        }
        joints
    }

    pub fn weapon_transform(
        self,
        joints: &JointTransforms,
        camera: Camera,
        yaw: f32,
        pitch: f32,
        first_person: bool,
        hands: HandPose,
    ) -> Mat4 {
        if !hands.item.is_some_and(Item::is_rifle) {
            return Mat4::IDENTITY;
        }
        if first_person {
            let (forward, right, up) = camera.basis();
            Mat4::from_cols(
                right.extend(0.0),
                up.extend(0.0),
                (-forward).extend(0.0),
                camera.eye.extend(1.0),
            ) * rifle_pose(&self, hands.aim, hands.lowered, true, 0.0, 0.0)
        } else {
            joints[Joint::Chest as usize]
                * rifle_pose(
                    &self,
                    hands.aim,
                    hands.lowered,
                    false,
                    -angle_between(self.body_yaw, yaw),
                    pitch,
                )
        }
    }
}

fn solve_leg(hip: Vec3, target: Vec3) -> (Vec3, Vec3) {
    let displacement = target - hip;
    let direction = displacement.normalize();
    let reach = displacement
        .length()
        .clamp(0.17, THIGH_LENGTH + SHIN_LENGTH - 0.002);
    let along = (THIGH_LENGTH.powi(2) - SHIN_LENGTH.powi(2) + reach.powi(2)) / (2.0 * reach);
    let bend = (THIGH_LENGTH.powi(2) - along.powi(2)).sqrt();
    let knee_forward = (Vec3::NEG_Z - direction * direction.dot(Vec3::NEG_Z)).normalize();
    (
        hip + direction * along + knee_forward * bend,
        hip + direction * reach,
    )
}

fn solve_arm(shoulder: Vec3, target: Vec3, pole: Vec3) -> (Vec3, Vec3) {
    let displacement = target - shoulder;
    let length = displacement.length();
    if length < 1e-4 {
        return (shoulder + Vec3::NEG_Y * SLEEVE_LENGTH, target);
    }
    let direction = displacement / length;
    let reach = length.clamp(0.05, SLEEVE_LENGTH + FOREARM_LENGTH - 0.002);
    let along = (SLEEVE_LENGTH.powi(2) - FOREARM_LENGTH.powi(2) + reach.powi(2)) / (2.0 * reach);
    let bend = (SLEEVE_LENGTH.powi(2) - along.powi(2)).max(0.0).sqrt();
    let pole = (pole - direction * pole.dot(direction)).normalize_or_zero();
    (
        shoulder + direction * along + pole * bend,
        shoulder + direction * reach,
    )
}

fn rifle_pose(
    pose: &Pose,
    aim: f32,
    lowered: f32,
    first_person: bool,
    yaw: f32,
    pitch: f32,
) -> Mat4 {
    let cycle = pose.gait * TAU;
    let breath = (pose.breath * TAU).sin() * (1.0 - pose.stride);
    let sway = 1.0 - 0.82 * aim;
    let (hip, sights) = if first_person {
        (vec3(0.130, -0.185, -0.285), vec3(0.012, -0.075, -0.300))
    } else {
        (vec3(0.080, 0.240, -0.340), vec3(0.060, 0.430, -0.440))
    };
    let mut position = hip.lerp(sights, aim);
    position.x += cycle.sin() * pose.stride * mix(0.006, 0.016, pose.run) * sway;
    position.y += (-(2.0 * cycle).cos() * pose.stride * mix(0.004, 0.012, pose.run)
        + breath * 0.0025)
        * sway;
    position.y -= pose.landing * mix(0.028, 0.010, aim);
    position.x += pose.look_sway.x * 0.010 * sway;
    position.y += pose.look_sway.y * 0.008 * sway;
    position.y -= 0.34 * lowered;
    position.z += 0.08 * lowered;
    let sway_pitch = (pose.lean.y * 0.022 + cycle.sin() * 0.010 * pose.stride) * sway;
    let sway_yaw = (pose.look_sway.x * 0.22 + cycle.sin() * 0.012 * pose.stride) * sway;
    let sway_roll = (pose.look_sway.x * 0.30 + cycle.sin() * 0.016 * pose.stride) * sway;
    let pitch = if first_person {
        sway_pitch
    } else {
        pitch * 0.92 + sway_pitch
    };
    let yaw = if first_person {
        sway_yaw + 0.03 * aim
    } else {
        yaw + sway_yaw
    };
    let roll = sway_roll - 0.03 * (1.0 - aim) * f32::from(u8::from(first_person))
        + 0.05 * aim * f32::from(u8::from(first_person));
    Mat4::from_translation(position) * rotation(pitch, yaw, roll)
}

fn move_towards(current: f32, target: f32, delta: f32) -> f32 {
    current + (target - current).clamp(-delta, delta)
}

fn limb(origin: Vec3, direction: Vec3) -> Mat4 {
    Mat4::from_rotation_translation(
        Quat::from_rotation_arc(Vec3::NEG_Y, direction.normalize()),
        origin,
    )
}

fn rotation(pitch: f32, yaw: f32, roll: f32) -> Mat4 {
    Mat4::from_rotation_y(yaw) * Mat4::from_rotation_x(pitch) * Mat4::from_rotation_z(roll)
}

fn angle_between(from: f32, to: f32) -> f32 {
    (to - from + PI).rem_euclid(TAU) - PI
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
