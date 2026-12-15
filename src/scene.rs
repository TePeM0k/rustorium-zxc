use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use glam::{IVec2, IVec3, Mat4, Quat, Vec2, Vec3, ivec2, ivec3, vec3};
use serde::{Deserialize, Serialize};

use crate::{
    camera::Perspective,
    character::HandAnimation,
    effects::{Effects, Smoke, Tracer},
    inventory::{Items, Stack},
    item::{Item, Pickaxe, rifle_model},
    net::{DropState, PlayerState},
    player::{Footstep, Movement, Player, PlayerProgress, PlayerView, Vitals},
    voxel::{Block, BlockHit, Mesh, VoxelWorld},
    weapon::WeaponVertex,
};

const PLATFORM_TOP: i32 = 12;
const SPAWN_FEET: Vec3 = vec3(35.5, PLATFORM_TOP as f32 + 1.0, 49.5);
const SPAWN_YAW: f32 = 0.085;
const SPAWN_PITCH: f32 = -0.13;
const FALL_TEST_PLATFORM_TOP: i32 = 1;
const VOID_HEIGHT: f32 = -16.0;
const BLOCK_REACH: f32 = 5.0;
const RIFLE_REACH: f32 = 90.0;
const RIFLE_INTERVAL: f32 = 0.075;
const RIFLE_HIP_SPREAD: f32 = 0.0075;
const RIFLE_AIM_SPREAD: f32 = 0.0012;
const RIFLE_BLOOM_PER_SHOT: f32 = 0.0022;
const RIFLE_BLOOM_MAX: f32 = 0.018;
const RIFLE_RECOIL: f32 = 2.1;
/// Front face of the barrel in `models/aek_545.obj`, in model-local space.
const RIFLE_MUZZLE: Vec3 = vec3(0.0, -0.012, -0.575);
pub const WORLD_SIZE: IVec3 = ivec3(80, 32, 72);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Terrain {
    #[default]
    Islands,
    Flat,
}

impl Terrain {
    pub const ALL: [Self; 2] = [Self::Islands, Self::Flat];

    pub fn label(self) -> &'static str {
        match self {
            Self::Islands => "Парящие острова",
            Self::Flat => "Равнина",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum GameMode {
    #[default]
    Survival,
    Creative,
}

impl GameMode {
    pub const ALL: [Self; 2] = [Self::Survival, Self::Creative];

    pub fn label(self) -> &'static str {
        match self {
            Self::Survival => "Выживание",
            Self::Creative => "Творческий",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct WorldSettings {
    pub name: String,
    pub terrain: Terrain,
    pub mode: GameMode,
    #[serde(default)]
    pub multiplayer: bool,
}

impl WorldSettings {
    pub const NAME_LIMIT: usize = 32;
}

#[derive(Clone, Copy)]
pub enum PlayerEvent {
    Footstep(Footstep),
    BlockImpact(Block),
    Hurt(u8),
    Died,
}

#[derive(Default)]
pub struct BlockControls {
    pub attack_pressed: bool,
    pub attack_held: bool,
    pub place_pressed: bool,
    pub aim_held: bool,
    pub slot: usize,
    pub first_person: bool,
}

#[derive(Default)]
pub struct EditResult {
    pub changed: bool,
    pub impact: Option<Block>,
    pub inventory_full: bool,
    /// The block change (cell and new block) that a multiplayer host should relay.
    pub edit: Option<([i32; 3], Block)>,
    /// Items spawned by this interaction that should be replicated.
    pub drops: Vec<DropState>,
}

struct Mining {
    cell: IVec3,
    progress: f32,
}

#[derive(Clone, Copy)]
pub struct DroppedItem {
    pub id: u64,
    pub position: Vec3,
    pub velocity: Vec3,
    pub stack: Stack,
    age: f32,
}

impl DroppedItem {
    fn state(self) -> DropState {
        DropState {
            id: self.id,
            position: self.position.to_array(),
            velocity: self.velocity.to_array(),
            stack: self.stack,
            age: self.age,
        }
    }
}

const DROP_GRAVITY: f32 = 18.0;
const DROP_PICKUP_DELAY: f32 = 0.8;
const DROP_PICKUP_DISTANCE: f32 = 1.4;
const DROP_LIFETIME: f32 = 300.0;
const DROP_VISUAL_SIZE: f32 = 0.55 / 1.5;
const DROP_RIFLE_SIZE: f32 = DROP_VISUAL_SIZE * 2.0;
const DROP_RADIUS: f32 = 0.14;
const DROP_HEIGHT: f32 = 0.28;
const DROP_COLLISION_EPSILON: f32 = 0.0001;
const DROP_MAX_STEP: f32 = 0.2;

const ZOOM_MIN: f32 = 1.0;
const ZOOM_MAX: f32 = 3.0;
const ZOOM_DEFAULT: f32 = 2.0;
const ZOOM_STEP: f32 = 0.25;
const ZOOM_SMOOTHING: f32 = 9.0;

#[derive(Clone, Copy)]
struct Zoom {
    enabled: bool,
    target: f32,
    current: f32,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            enabled: false,
            target: ZOOM_DEFAULT,
            current: ZOOM_MIN,
        }
    }
}

impl Zoom {
    fn toggle(&mut self) {
        self.enabled = !self.enabled;
    }

    /// Returns true when the wheel changed the selected zoom level.
    fn adjust(&mut self, steps: f32) -> bool {
        if !self.enabled || steps == 0.0 {
            return false;
        }
        let target = (self.target + steps * ZOOM_STEP).clamp(ZOOM_MIN, ZOOM_MAX);
        if target == self.target {
            return false;
        }
        self.target = target;
        true
    }

    fn step(&mut self, dt: f32) {
        let goal = if self.enabled { self.target } else { ZOOM_MIN };
        self.current += (goal - self.current) * (1.0 - (-ZOOM_SMOOTHING * dt).exp());
        if (goal - self.current).abs() < 0.001 {
            self.current = goal;
        }
    }

    fn factor(self) -> f32 {
        self.current
    }

    fn active(self) -> bool {
        self.enabled
    }
}

pub struct Scene {
    world: VoxelWorld,
    block_edits: BTreeMap<[i32; 3], Block>,
    player: Player,
    pub items: Items,
    hands: HandAnimation,
    mining: Option<Mining>,
    drops: Vec<DroppedItem>,
    removed_drops: Vec<u64>,
    player_id: u32,
    next_drop: u32,
    zoom: Zoom,
    fire_cooldown: f32,
    bloom: f32,
    rng: u64,
    effects: Effects,
}

#[derive(Deserialize, Serialize)]
pub struct SceneProgress {
    block_edits: Vec<([i32; 3], Block)>,
    items: Items,
    player: PlayerProgress,
}

impl Scene {
    fn new(world: VoxelWorld, player: Player) -> Self {
        Self {
            world,
            block_edits: BTreeMap::new(),
            player,
            items: Items::default(),
            hands: HandAnimation::default(),
            mining: None,
            drops: Vec::new(),
            removed_drops: Vec::new(),
            player_id: 0,
            next_drop: 0,
            zoom: Zoom::default(),
            fire_cooldown: 0.0,
            bloom: 0.0,
            rng: 0x9e37_79b9_7f4a_7c15,
            effects: Effects::default(),
        }
    }

    pub fn for_world(settings: &WorldSettings) -> Self {
        let mut scene = match settings.terrain {
            Terrain::Islands => Self::demo(),
            Terrain::Flat => Self::flat(),
        };
        if settings.mode == GameMode::Creative {
            scene.toggle_admin();
        } else {
            scene.items.collect_item(Item::Pickaxe(Pickaxe::Wood));
            scene.items.collect_item(Item::Rifle);
        }
        scene
    }

    pub fn progress(&self) -> SceneProgress {
        SceneProgress {
            block_edits: self
                .block_edits
                .iter()
                .map(|(&cell, &block)| (cell, block))
                .collect(),
            items: self.items.clone(),
            player: self.player.progress(),
        }
    }

    pub fn restore(&mut self, progress: SceneProgress) -> Result<()> {
        let SceneProgress {
            block_edits,
            items,
            player,
        } = progress;
        ensure!(items.is_valid(), "invalid saved inventory");
        ensure!(
            block_edits
                .iter()
                .all(|(cell, _)| self.world.contains(IVec3::from_array(*cell))),
            "saved block edit is outside the world",
        );
        self.player =
            Player::from_progress(player, items.is_admin()).context("invalid saved player")?;
        self.items = items;
        for (cell, block) in block_edits {
            self.edit_block(IVec3::from_array(cell), block);
        }
        Ok(())
    }

    pub fn demo() -> Self {
        let mut world = VoxelWorld::new(WORLD_SIZE);
        island(&mut world, ivec2(38, 40), ivec2(13, 11), PLATFORM_TOP, 9);
        island(&mut world, ivec2(16, 17), ivec2(4, 3), 14, 5);
        island(&mut world, ivec2(40, 11), ivec2(4, 3), 10, 6);
        island(&mut world, ivec2(59, 16), ivec2(5, 3), 11, 6);

        for z in 32..49 {
            let x = 39 - (z - 30) / 5;
            world.set(ivec3(x, PLATFORM_TOP, z), Block::Gravel);
            if z % 4 != 1 {
                world.set(ivec3(x + 1, PLATFORM_TOP, z), Block::Gravel);
            }
        }

        for (x, z, height) in [
            (39, 31, 1),
            (40, 31, 1),
            (40, 30, 2),
            (39, 29, 2),
            (38, 29, 1),
            (29, 34, 1),
            (28, 34, 1),
            (29, 33, 2),
            (47, 45, 1),
            (48, 45, 1),
            (47, 46, 2),
        ] {
            for y in 1..=height {
                world.set(ivec3(x, PLATFORM_TOP + y, z), Block::Stone);
            }
        }

        oak(&mut world, ivec3(30, PLATFORM_TOP + 1, 38));
        oak(&mut world, ivec3(46, PLATFORM_TOP + 1, 34));
        oak(&mut world, ivec3(59, 12, 16));
        parkour(&mut world);

        // Extend the platform past the start-side edge so a straight walk backwards reaches it.
        for z in 46..=62 {
            for x in 29..=42 {
                world.set(ivec3(x, FALL_TEST_PLATFORM_TOP, z), Block::Stone);
            }
        }

        Self::new(world, spawn_player(SPAWN_FEET))
    }

    fn flat() -> Self {
        let mut world = VoxelWorld::new(WORLD_SIZE);
        for z in 0..WORLD_SIZE.z {
            for x in 0..WORLD_SIZE.x {
                for (depth, block) in [Block::Grass, Block::Dirt, Block::Dirt, Block::Stone]
                    .into_iter()
                    .enumerate()
                {
                    world.set(ivec3(x, PLATFORM_TOP - depth as i32, z), block);
                }
            }
        }
        Self::new(world, spawn_player(SPAWN_FEET))
    }

    pub fn player_view(
        &self,
        perspective: Perspective,
        interpolation: f32,
        aspect: f32,
    ) -> PlayerView {
        self.player.view(
            &self.world,
            perspective,
            interpolation,
            aspect,
            self.hands.pose(),
            self.zoom.factor(),
        )
    }

    pub fn mesh(&self) -> Mesh {
        self.world.mesh()
    }

    /// Snapshot of every block change relative to the generated base terrain.
    pub fn block_edits(&self) -> Vec<([i32; 3], Block)> {
        self.block_edits
            .iter()
            .map(|(&cell, &block)| (cell, block))
            .collect()
    }

    /// Applies a block change received from another player without queueing it for a save.
    pub fn network_edit(&mut self, cell: IVec3, block: Block) -> bool {
        if !self.world.contains(cell) || self.world.get(cell) == block {
            return false;
        }
        self.edit_block(cell, block);
        true
    }

    /// Local player snapshot for multiplayer replication.
    pub fn net_state(&self, held: Option<Item>) -> PlayerState {
        PlayerState {
            id: 0,
            feet: self.player.feet().to_array(),
            yaw: self.player.yaw(),
            pitch: self.player.pitch(),
            velocity_y: self.player.velocity().y,
            grounded: self.player.grounded(),
            held,
        }
    }

    /// Sets the id used for dropped-item ids generated by this scene.
    pub fn set_player_id(&mut self, id: u32) {
        self.player_id = id;
    }

    fn new_drop_id(&mut self) -> u64 {
        let id = (u64::from(self.player_id) << 32) | u64::from(self.next_drop);
        self.next_drop = self.next_drop.wrapping_add(1);
        id
    }

    fn push_drop(&mut self, position: Vec3, velocity: Vec3, stack: Stack) -> DropState {
        let drop = DroppedItem {
            id: self.new_drop_id(),
            position,
            velocity,
            stack,
            age: 0.0,
        };
        self.drops.push(drop);
        drop.state()
    }

    /// Adds a drop received from another player.
    pub fn add_drop(&mut self, drop: DropState) -> bool {
        if self.drops.iter().any(|existing| existing.id == drop.id) {
            return false;
        }
        let item = DroppedItem {
            id: drop.id,
            position: Vec3::from_array(drop.position),
            velocity: Vec3::from_array(drop.velocity),
            stack: drop.stack,
            age: drop.age,
        };
        self.drops.push(item);
        true
    }

    /// Removes a drop that another player picked up.
    pub fn remove_drop(&mut self, id: u64) -> bool {
        let before = self.drops.len();
        self.drops.retain(|drop| drop.id != id);
        self.drops.len() != before
    }

    pub fn drops_snapshot(&self) -> Vec<DropState> {
        self.drops.iter().copied().map(DroppedItem::state).collect()
    }

    /// Drains ids of drops that were picked up or expired and must be removed remotely.
    pub fn take_removed_drops(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.removed_drops)
    }

    pub fn vitals(&self) -> Vitals {
        self.player.vitals()
    }

    pub fn look(&mut self, delta: Vec2, sensitivity: f32) {
        self.player.look(
            delta,
            sensitivity * (1.0 - 0.35 * self.hands.aim()) / self.zoom.factor(),
        );
    }

    pub fn toggle_zoom(&mut self) {
        self.zoom.toggle();
    }

    pub fn zoom_active(&self) -> bool {
        self.zoom.active()
    }

    /// Wheel steps feed the zoom while it is active; hotbar scrolling is skipped then.
    pub fn adjust_zoom(&mut self, steps: f32) -> bool {
        self.zoom.adjust(steps)
    }

    pub fn toggle_admin(&mut self) -> bool {
        let enabled = !self.items.is_admin();
        self.items.set_admin(enabled);
        self.player.set_admin(enabled);
        self.stop_mining();
        enabled
    }

    pub fn toggle_flight(&mut self) {
        self.player.toggle_flight();
    }

    pub fn block_target(&self, interpolation: f32) -> Option<BlockHit> {
        let camera = self.player.aim_camera(interpolation);
        self.world
            .raycast(camera.eye, camera.basis().0, BLOCK_REACH)
    }

    pub fn stop_mining(&mut self) {
        self.mining = None;
    }

    pub fn drop_hotbar(&mut self, index: usize, all: bool) -> Option<DropState> {
        let stack = self.items.take_hotbar(index, all)?;
        let camera = self.player.aim_camera(1.0);
        let (forward, _, _) = camera.basis();
        let position = camera.eye + forward * 0.7;
        Some(self.push_drop(position, forward * 2.5 + Vec3::Y * 2.0, stack))
    }

    pub fn drop_mesh(&self) -> Mesh {
        let mut mesh = Mesh::default();
        for drop in &self.drops {
            if drop.stack.item == Item::Block(Block::Air) || drop.stack.item.is_rifle() {
                continue;
            }
            let source = drop.stack.item.cached_mesh();
            let Some((min, max)) = source.bounds() else {
                continue;
            };
            let local_center = (min + max) * 0.5;
            let size = (max - min).max_element();
            if size <= 0.0 {
                continue;
            }
            let scale = DROP_VISUAL_SIZE / size;
            let bob = (drop.age * 3.0).sin() * 0.03;
            let position = drop.position + Vec3::Y * (DROP_VISUAL_SIZE * 0.5 + bob);
            let rotation = Quat::from_rotation_y(drop.age * 1.4)
                * Quat::from_rotation_z((drop.age * 1.7).sin() * 0.18);
            let transform = Mat4::from_translation(position)
                * Mat4::from_quat(rotation)
                * Mat4::from_scale(Vec3::splat(scale))
                * Mat4::from_translation(-local_center);
            mesh.append_transformed(source, transform);
        }
        mesh
    }

    /// Bakes every dropped A-545 into world-space vertices so it keeps its own textures.
    pub fn weapon_drop_mesh(&self) -> (Vec<WeaponVertex>, Vec<u32>) {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let model = rifle_model();
        let Some(first) = model.vertices.first() else {
            return (vertices, indices);
        };

        let mut min = Vec3::from_array(first.position);
        let mut max = min;
        for vertex in &model.vertices[1..] {
            let position = Vec3::from_array(vertex.position);
            min = min.min(position);
            max = max.max(position);
        }
        let local_center = (min + max) * 0.5;
        let size = (max - min).max_element();
        if size <= 0.0 {
            return (vertices, indices);
        }
        let scale = DROP_RIFLE_SIZE / size;

        for drop in &self.drops {
            if !drop.stack.item.is_rifle() {
                continue;
            }
            let bob = (drop.age * 3.0).sin() * 0.03;
            let position = drop.position + Vec3::Y * (DROP_RIFLE_SIZE * 0.5 + bob);
            let rotation = Quat::from_rotation_y(drop.age * 1.4)
                * Quat::from_rotation_z((drop.age * 1.7).sin() * 0.18);
            let transform = Mat4::from_translation(position)
                * Mat4::from_quat(rotation)
                * Mat4::from_scale(Vec3::splat(scale))
                * Mat4::from_translation(-local_center);
            let normal_transform = transform.inverse().transpose();
            let offset = vertices.len() as u32;

            for vertex in &model.vertices {
                vertices.push(WeaponVertex {
                    position: transform
                        .transform_point3(Vec3::from_array(vertex.position))
                        .to_array(),
                    normal: normal_transform
                        .transform_vector3(Vec3::from_array(vertex.normal))
                        .normalize()
                        .to_array(),
                    uv: vertex.uv,
                });
            }
            indices.extend(model.indices.iter().map(|&index| index + offset));
        }
        (vertices, indices)
    }

    /// True when the item's small AABB overlaps any solid voxel.
    fn drop_collides(world: &VoxelWorld, position: Vec3) -> bool {
        let epsilon = DROP_COLLISION_EPSILON;
        let min = Vec3::new(
            position.x - DROP_RADIUS + epsilon,
            position.y + epsilon,
            position.z - DROP_RADIUS + epsilon,
        );
        let max = Vec3::new(
            position.x + DROP_RADIUS - epsilon,
            position.y + DROP_HEIGHT - epsilon,
            position.z + DROP_RADIUS - epsilon,
        );
        let from = min.floor().as_ivec3();
        let to = max.floor().as_ivec3();
        for y in from.y..=to.y {
            for z in from.z..=to.z {
                for x in from.x..=to.x {
                    if world.is_solid(ivec3(x, y, z)) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Moves one axis as far as possible without entering a solid voxel.
    fn move_drop_axis(world: &VoxelWorld, drop: &mut DroppedItem, axis: Vec3, distance: f32) {
        if distance == 0.0 {
            return;
        }
        let candidate = drop.position + axis * distance;
        if !Self::drop_collides(world, candidate) {
            drop.position = candidate;
            return;
        }

        let mut safe = 0.0;
        let mut blocked = 1.0;
        for _ in 0..8 {
            let middle = (safe + blocked) * 0.5;
            if Self::drop_collides(world, drop.position + axis * (distance * middle)) {
                blocked = middle;
            } else {
                safe = middle;
            }
        }
        drop.position += axis * (distance * safe);

        if axis == Vec3::X {
            drop.velocity.x = 0.0;
        } else if axis == Vec3::Z {
            drop.velocity.z = 0.0;
        } else {
            if distance < 0.0 {
                drop.velocity.x *= 0.7;
                drop.velocity.z *= 0.7;
            }
            drop.velocity.y = 0.0;
        }
    }

    fn move_drop(world: &VoxelWorld, drop: &mut DroppedItem, dt: f32) {
        // Recover if a block was placed on top of a resting item.
        for _ in 0..8 {
            if !Self::drop_collides(world, drop.position) {
                break;
            }
            drop.position.y += 0.02;
        }

        drop.velocity.y -= DROP_GRAVITY * dt;
        let displacement = drop.velocity * dt;
        let steps = ((displacement.length() / DROP_MAX_STEP).ceil() as usize).max(1);
        let step = dt / steps as f32;
        for _ in 0..steps {
            Self::move_drop_axis(world, drop, Vec3::X, drop.velocity.x * step);
            Self::move_drop_axis(world, drop, Vec3::Z, drop.velocity.z * step);
            Self::move_drop_axis(world, drop, Vec3::Y, drop.velocity.y * step);
        }
    }

    fn step_drops(&mut self, dt: f32) {
        let feet = self.player.feet();
        let mut collected = Vec::new();
        for (index, drop) in self.drops.iter_mut().enumerate() {
            drop.age += dt;
            Self::move_drop(&self.world, drop, dt);
            if drop.age >= DROP_PICKUP_DELAY
                && drop.position.distance(feet + Vec3::Y * 0.9) <= DROP_PICKUP_DISTANCE
            {
                let count = self.items.collect_stack(drop.stack);
                if count == drop.stack.count {
                    collected.push((index, drop.id));
                } else if count > 0 {
                    drop.stack.count -= count;
                }
            }
        }
        for (index, id) in collected.into_iter().rev() {
            self.drops.remove(index);
            self.removed_drops.push(id);
        }
        let mut expired = Vec::new();
        self.drops.retain(|drop| {
            let keep = drop.age < DROP_LIFETIME;
            if !keep {
                expired.push(drop.id);
            }
            keep
        });
        self.removed_drops.extend(expired);
    }

    pub fn stop_aiming(&mut self) {
        self.hands.release_aim();
    }

    pub fn mining_progress(&self) -> f32 {
        self.mining.as_ref().map_or(0.0, |mining| mining.progress)
    }

    pub fn effects(&self) -> &Effects {
        &self.effects
    }

    fn random(&mut self) -> f32 {
        let mut state = self.rng;
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        self.rng = state;
        state as f32 / u64::MAX as f32
    }

    fn fire_rifle(&mut self, first_person: bool) -> Option<BlockHit> {
        if self.fire_cooldown > 0.0 {
            return None;
        }
        self.fire_cooldown = RIFLE_INTERVAL;
        let aim = self.hands.aim();
        self.hands.fire(1.0);

        let camera = self.player.aim_camera(1.0);
        let perspective = if first_person {
            Perspective::FirstPerson
        } else {
            Perspective::Behind
        };
        let view = self.player.view(
            &self.world,
            perspective,
            1.0,
            1.0,
            self.hands.pose().with_item(Some(Item::Rifle)),
            self.zoom.factor(),
        );
        let (forward, right, up) = camera.basis();
        let base_spread = if aim > 0.5 {
            RIFLE_AIM_SPREAD
        } else {
            RIFLE_HIP_SPREAD
        };
        let spread = base_spread + self.bloom;
        self.bloom = (self.bloom + RIFLE_BLOOM_PER_SHOT).min(RIFLE_BLOOM_MAX);
        let angle = self.random() * std::f32::consts::TAU;
        let radius = self.random().sqrt() * spread;
        let direction = (forward + (right * angle.cos() + up * angle.sin()) * radius).normalize();
        let origin = view.weapon_transform.transform_point3(RIFLE_MUZZLE);
        self.player.kick(RIFLE_RECOIL * (1.0 - 0.25 * aim));

        let hit = self.world.raycast(origin, direction, RIFLE_REACH);
        let end = hit.map_or_else(
            || origin + direction * RIFLE_REACH,
            |hit| origin + direction * hit.distance,
        );
        self.effects.tracers.push(Tracer {
            start: origin,
            end,
            age: 0.0,
            life: 0.09,
        });
        for _ in 0..5 {
            let drift = self.random();
            let sideways = (self.random() - 0.5) * 0.55;
            let rise = 0.18 + self.random() * 0.45;
            let life = 0.35 + self.random() * 0.30;
            let size = 0.035 + self.random() * 0.025;
            self.effects.smoke.push(Smoke {
                position: origin + right * ((drift - 0.5) * 0.035),
                velocity: forward * (0.7 + drift * 0.5) + right * sideways + up * rise,
                age: 0.0,
                life,
                size,
            });
        }
        hit
    }

    pub fn interact(
        &mut self,
        target: Option<BlockHit>,
        controls: BlockControls,
        elapsed: f32,
    ) -> EditResult {
        let held = self.items.hotbar(controls.slot).map(|stack| stack.item);
        self.hands.step(held, controls.aim_held, elapsed);
        let mut result = EditResult::default();
        if held.is_some_and(Item::is_rifle) {
            self.stop_mining();
            if (controls.attack_held || controls.attack_pressed)
                && let Some(hit) = self.fire_rifle(controls.first_person)
            {
                result.impact = Some(hit.block);
            }
            return result;
        }
        let attack = (controls.attack_pressed || controls.attack_held) && self.hands.ready();
        if attack {
            self.hands.strike(1.0);
        }

        if !controls.attack_held
            || controls.attack_pressed
            || self
                .mining
                .as_ref()
                .is_some_and(|mining| target.is_none_or(|hit| hit.cell != mining.cell))
        {
            self.stop_mining();
        }
        let Some(hit) = target else {
            return result;
        };
        if attack {
            result.impact = Some(hit.block);
        }
        let admin = self.items.is_admin();
        let can_mine = held.map_or(hit.block != Block::Stone, |item| item.can_mine(hit.block));
        let break_block = if admin {
            controls.attack_pressed || attack
        } else if controls.attack_held && can_mine {
            self.mine(hit, elapsed, held)
        } else {
            false
        };
        if break_block {
            if !admin {
                let position = hit.cell.as_vec3() + Vec3::splat(0.5);
                let drop = self.push_drop(
                    position,
                    Vec3::Y * 2.0,
                    Stack {
                        item: Item::Block(hit.block),
                        count: 1,
                    },
                );
                result.drops.push(drop);
            }
            self.edit_block(hit.cell, Block::Air);
            self.stop_mining();
            result.changed = true;
            result.impact = Some(hit.block);
            result.edit = Some((hit.cell.to_array(), Block::Air));
        } else if controls.place_pressed
            && let Some(block) = held.and_then(Item::block)
            && self.place_block(hit, block)
        {
            self.items.consume(controls.slot);
            if !attack {
                self.hands.strike(0.64);
            }
            result.changed = true;
            result.impact = Some(block);
            result.edit = Some(((hit.cell + hit.normal).to_array(), block));
        }
        result
    }

    fn mine(&mut self, hit: BlockHit, elapsed: f32, held: Option<Item>) -> bool {
        if let Some(mining) = &mut self.mining {
            let before = mining.progress;
            let duration = held.map_or_else(
                || hit.block.break_time(),
                |item| item.mining_time(hit.block),
            );
            mining.progress = (before + elapsed / duration).min(1.0);
            return before < 1.0 && mining.progress == 1.0;
        }
        self.mining = Some(Mining {
            cell: hit.cell,
            progress: 0.0,
        });
        false
    }

    fn place_block(&mut self, hit: BlockHit, block: Block) -> bool {
        let cell = hit.cell + hit.normal;
        if !self.world.contains(cell)
            || self.world.is_solid(cell)
            || self.player.overlaps_block(cell)
        {
            return false;
        }
        self.edit_block(cell, block);
        true
    }

    fn edit_block(&mut self, cell: IVec3, block: Block) {
        self.world.set(cell, block);
        self.block_edits.insert(cell.to_array(), block);
    }

    pub fn step(&mut self, movement: Movement, dt: f32) -> Option<PlayerEvent> {
        self.zoom.step(dt);
        self.fire_cooldown = (self.fire_cooldown - dt).max(0.0);
        self.bloom = (self.bloom - RIFLE_BLOOM_MAX * dt).max(0.0);
        self.effects.step(dt);
        self.step_drops(dt);
        let before = self.vitals();
        if before.is_dead() {
            return None;
        }
        let footstep = self.player.step(&self.world, movement, dt);
        if self.player.fell_below(VOID_HEIGHT) {
            if self.items.is_admin() {
                self.return_to_spawn();
                return None;
            } else {
                self.player.die();
            }
        }
        let after = self.vitals();
        if after.is_dead() {
            Some(PlayerEvent::Died)
        } else if after.health() < before.health() {
            Some(PlayerEvent::Hurt(before.health() - after.health()))
        } else {
            footstep.map(PlayerEvent::Footstep)
        }
    }

    pub fn return_to_spawn(&mut self) {
        self.player
            .return_to(self.spawn_position(), SPAWN_YAW, SPAWN_PITCH);
        self.stop_mining();
    }

    pub fn respawn_player(&mut self) {
        self.player = spawn_player(self.spawn_position());
        self.player.set_admin(self.items.is_admin());
        self.player.reappear();
        self.hands = HandAnimation::default();
        self.stop_mining();
    }

    fn spawn_position(&self) -> Vec3 {
        let mut cell = SPAWN_FEET.as_ivec3();
        while self.world.is_solid(cell) || self.world.is_solid(cell + IVec3::Y) {
            cell.y += 1;
        }
        SPAWN_FEET.with_y(cell.y as f32)
    }
}

fn spawn_player(position: Vec3) -> Player {
    Player::new(position, SPAWN_YAW, SPAWN_PITCH)
}

fn island(world: &mut VoxelWorld, center: IVec2, radii: IVec2, top: i32, depth: i32) {
    for layer in 0..depth {
        let shrink = layer * layer / (depth * 2);
        let radius = (radii - IVec2::splat(shrink)).max(IVec2::ONE);
        let chamfer = radius.min_element().min(3);
        for dz in -radius.y..=radius.y {
            for dx in -radius.x..=radius.x {
                let edge_x = (dx.abs() - radius.x + chamfer).max(0);
                let edge_z = (dz.abs() - radius.y + chamfer).max(0);
                if edge_x + edge_z > chamfer {
                    continue;
                }
                let block = match layer {
                    0 => Block::Grass,
                    1 | 2 => Block::Dirt,
                    _ => Block::Stone,
                };
                world.set(ivec3(center.x + dx, top - layer, center.y + dz), block);
            }
        }
    }
}

fn parkour(world: &mut VoxelWorld) {
    let northwest = [
        (29, PLATFORM_TOP, 29),
        (28, 12, 27),
        (26, 12, 26),
        (24, 13, 25),
        (24, 13, 24),
        (22, 13, 23),
        (20, 13, 22),
        (18, 14, 22),
        (17, 14, 20),
    ];
    let north = [
        (35, PLATFORM_TOP, 29),
        (35, 12, 26),
        (36, 11, 24),
        (37, 11, 21),
        (38, 11, 21),
        (39, 10, 19),
        (39, 10, 16),
        (40, 10, 14),
    ];
    let northeast = [
        (48, PLATFORM_TOP, 29),
        (49, 12, 27),
        (51, 13, 26),
        (53, 13, 25),
        (55, 12, 24),
        (55, 12, 23),
        (57, 12, 21),
        (57, 11, 19),
    ];

    for route in [northwest.as_slice(), &north, &northeast] {
        for (index, &(x, y, z)) in route.iter().enumerate() {
            let block = if index == 0 || index + 1 == route.len() {
                Block::Gravel
            } else {
                Block::Stone
            };
            world.set(ivec3(x, y, z), block);
        }
    }
}

fn oak(world: &mut VoxelWorld, base: IVec3) {
    for (height, radius) in [(3, 2_i32), (4, 3), (5, 2), (6, 1)] {
        for z in -radius..=radius {
            for x in -radius..=radius {
                if x.abs() + z.abs() <= radius + 1 {
                    world.set(base + ivec3(x, height, z), Block::Leaves);
                }
            }
        }
    }
    for height in 0..=4 {
        world.set(base + IVec3::Y * height, Block::Wood);
    }
    world.set(base + ivec3(1, 3, 0), Block::Wood);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::{MAX_HEALTH, MAX_HUNGER};

    #[test]
    fn zoom_is_smooth_limited_and_ignores_the_wheel_when_inactive() {
        fn fov(scene: &Scene) -> f32 {
            scene.player_view(Perspective::default(), 1.0, 1.6).fov_y
        }

        let mut scene = block_test_scene();
        let base = fov(&scene);
        assert!(!scene.zoom_active());
        assert!(!scene.adjust_zoom(1.0));

        scene.toggle_zoom();
        assert!(scene.zoom_active());
        assert!(scene.adjust_zoom(1.0));
        assert!(scene.adjust_zoom(100.0));
        assert!(!scene.adjust_zoom(100.0));
        for _ in 0..120 {
            scene.zoom.step(1.0 / 120.0);
        }
        let zoomed = fov(&scene);
        assert!(zoomed < base, "{zoomed} {base}");
        assert!(zoomed > 0.0);

        scene.toggle_zoom();
        assert!(!scene.adjust_zoom(1.0));
        for _ in 0..240 {
            scene.zoom.step(1.0 / 120.0);
        }
        assert!((fov(&scene) - base).abs() < 0.001);
    }

    #[test]
    fn walking_backwards_from_spawn_reaches_lethal_platform_and_can_respawn() {
        let dt = 1.0 / 120.0;
        let mut scene = Scene::demo();
        for _ in 0..720 {
            assert!(scene.step(Movement::default(), dt).is_none());
        }
        scene.return_to_spawn();
        assert_eq!(scene.vitals().hunger(), MAX_HUNGER - 1);

        let backwards = Movement {
            direction: -Vec2::Y,
            ..Movement::default()
        };
        let deaths = (0..360)
            .filter_map(|_| scene.step(backwards, dt))
            .filter(|event| matches!(event, PlayerEvent::Died))
            .count();
        assert_eq!(deaths, 1);
        assert!(scene.vitals().is_dead());
        let view = scene.player_view(Perspective::default(), 1.0, 1.6);
        assert_eq!(view.position.y, (FALL_TEST_PLATFORM_TOP + 1) as f32);

        scene.respawn_player();
        let view = scene.player_view(Perspective::default(), 1.0, 1.6);
        assert_eq!(view.position, SPAWN_FEET);
        assert_eq!(view.vitals.health(), MAX_HEALTH);
        assert_eq!(view.vitals.hunger(), MAX_HUNGER);
    }

    #[test]
    fn fall_damage_and_void_death_emit_distinct_events_once() {
        let mut world = VoxelWorld::new(ivec3(3, 8, 3));
        world.set(ivec3(1, 0, 1), Block::Stone);
        let mut scene = Scene::new(world, Player::new(vec3(1.5, 5.0, 1.5), 0.0, 0.0));
        let dt = 1.0 / 120.0;
        let mut events = (0..240).filter_map(|_| scene.step(Movement::default(), dt));
        assert!(matches!(events.next(), Some(PlayerEvent::Hurt(15))));
        assert!(events.next().is_none());

        scene.player = Player::new(vec3(0.5, 5.0, 0.5), 0.0, 0.0);
        let mut events = (0..240).filter_map(|_| scene.step(Movement::default(), dt));
        assert!(matches!(events.next(), Some(PlayerEvent::Died)));
        assert!(events.next().is_none());
    }

    fn block_test_scene() -> Scene {
        let mut world = VoxelWorld::new(IVec3::splat(6));
        world.set(ivec3(2, 2, 1), Block::Stone);
        world.set(ivec3(2, 2, 2), Block::Dirt);
        Scene::new(world, Player::new(vec3(2.5, 1.0, 4.5), 0.0, 0.0))
    }

    fn rifle_test_scene() -> Scene {
        let mut world = VoxelWorld::new(ivec3(20, 10, 20));
        world.set(ivec3(10, 3, 5), Block::Stone);
        let mut scene = Scene::new(world, Player::new(vec3(10.5, 2.0, 9.5), 0.0, 0.0));
        scene.items.collect_item(Item::Rifle);
        scene
    }

    #[test]
    fn rifle_fires_raycast_tracers_with_recoil_smoke_and_spread() {
        let mut scene = rifle_test_scene();
        let fire = || BlockControls {
            attack_pressed: true,
            ..BlockControls::default()
        };
        let edit = scene.interact(None, fire(), 0.0);
        assert_eq!(edit.impact, Some(Block::Stone));
        assert_eq!(scene.effects().tracers.len(), 1);
        assert_eq!(scene.effects().smoke.len(), 5);
        let tracer = &scene.effects().tracers[0];
        assert!(tracer.end.distance(tracer.start) < RIFLE_REACH);

        // The cooldown prevents a second bullet in the same frame.
        scene.interact(None, fire(), 0.0);
        assert_eq!(scene.effects().tracers.len(), 1);

        scene.step(Movement::default(), 1.0 / 120.0);
        assert!(
            scene.player.aim_camera(1.0).pitch > 0.0,
            "the shot must kick the view up"
        );

        let mut directions = Vec::new();
        for _ in 0..8 {
            scene.fire_cooldown = 0.0;
            scene.interact(None, fire(), 0.0);
            let tracer = scene.effects().tracers.last().unwrap();
            directions.push((tracer.end - tracer.start).normalize());
        }
        assert!(
            directions
                .windows(2)
                .any(|pair| pair[0].distance(pair[1]) > 1e-5),
            "successive bullets must not share one identical ray"
        );

        scene.step(Movement::default(), 0.1);
        assert!(scene.effects().tracers.is_empty(), "tracers must expire");
        assert!(!scene.effects().smoke.is_empty(), "smoke lasts longer");
    }

    #[test]
    fn survival_mining_requires_a_continuous_hold_and_placement_consumes_a_block() {
        let mut scene = block_test_scene();
        let target = scene.block_target(1.0);
        let attack = || BlockControls {
            attack_held: true,
            ..BlockControls::default()
        };
        let place = || BlockControls {
            place_pressed: true,
            ..BlockControls::default()
        };
        let dt = 0.1;
        for _ in 0..4 {
            assert!(!scene.interact(target, attack(), dt).changed);
        }
        scene.interact(target, BlockControls::default(), dt);
        assert_eq!(scene.mining_progress(), 0.0);
        for _ in 0..4 {
            assert!(!scene.interact(target, attack(), dt).changed);
        }
        assert!(scene.interact(target, attack(), dt).changed);
        assert_eq!(scene.drops.len(), 1);
        assert_eq!(scene.drops[0].stack.item, Item::Block(Block::Dirt));
        assert!(scene.items.hotbar(0).is_none());

        scene.drops[0].age = DROP_PICKUP_DELAY;
        let drop = scene.drops[0];
        scene.player = Player::new(drop.position - Vec3::Y * 0.9, 0.0, 0.0);
        scene.step(Movement::default(), dt);
        assert!(scene.drops.is_empty());
        assert_eq!(
            scene.items.hotbar(0).unwrap().item,
            Item::Block(Block::Dirt)
        );
        scene.player = Player::new(vec3(2.5, 1.0, 4.5), 0.0, 0.0);

        let stone = scene.block_target(1.0);
        assert!(scene.interact(stone, place(), dt).changed);
        assert_eq!(scene.world.get(ivec3(2, 2, 2)), Block::Dirt);
        assert!(scene.items.hotbar(0).is_none());
    }

    #[test]
    fn survival_mining_respects_wood_and_stone_durations() {
        let dt = 0.125;
        let attack = || BlockControls {
            attack_held: true,
            ..BlockControls::default()
        };
        for (block, expected_steps) in [(Block::Wood, 20), (Block::Dirt, 3)] {
            let mut scene = block_test_scene();
            let cell = scene.block_target(1.0).unwrap().cell;
            scene.world.set(cell, block);
            let target = scene.block_target(1.0);

            // Step zero starts mining. Rounding can add one more step before the block breaks.
            let broken_at =
                (0..=expected_steps + 1).find(|_| scene.interact(target, attack(), dt).changed);
            assert!(
                broken_at.is_some_and(|step| step >= expected_steps),
                "{block:?}"
            );
            assert_eq!(scene.drops[0].stack.item, Item::Block(block));
        }
    }

    #[test]
    fn stone_requires_a_pickaxe_in_survival() {
        let dt = 0.125;
        let attack = || BlockControls {
            attack_held: true,
            ..BlockControls::default()
        };
        let mut scene = block_test_scene();
        let cell = scene.block_target(1.0).unwrap().cell;
        scene.world.set(cell, Block::Stone);
        let target = scene.block_target(1.0);
        for _ in 0..80 {
            assert!(!scene.interact(target, attack(), dt).changed);
        }
        assert_eq!(scene.world.get(cell), Block::Stone);
        assert!(scene.drops.is_empty());

        scene.items.collect_item(Item::Pickaxe(Pickaxe::Wood));
        let broken_at = (0..=80).find(|_| scene.interact(target, attack(), dt).changed);
        assert!(broken_at.is_some_and(|step| (25..=27).contains(&step)));
        assert_eq!(scene.drops[0].stack.item, Item::Block(Block::Stone));
    }

    #[test]
    fn dropped_items_cannot_be_picked_up_immediately() {
        let mut scene = block_test_scene();
        scene.items.collect_item(Item::Block(Block::Dirt));
        scene.drop_hotbar(0, false);
        scene.drops[0].velocity = Vec3::ZERO;
        let position = scene.drops[0].position;
        scene.player = Player::new(position - Vec3::Y * 0.9, 0.0, 0.0);

        scene.step(Movement::default(), 0.1);
        assert_eq!(
            scene.drops.len(),
            1,
            "the thrower must not pick it up at once"
        );

        scene.drops[0].age = DROP_PICKUP_DELAY;
        let position = scene.drops[0].position;
        scene.player = Player::new(position - Vec3::Y * 0.9, 0.0, 0.0);
        scene.step(Movement::default(), 0.1);
        assert!(scene.drops.is_empty());
        assert_eq!(
            scene.items.hotbar(0).map(|stack| stack.item),
            Some(Item::Block(Block::Dirt))
        );
    }

    #[test]
    fn networked_drops_round_trip_and_report_pickups() {
        let mut scene = block_test_scene();
        scene.set_player_id(3);
        scene.items.collect_item(Item::Block(Block::Dirt));
        let drop = scene.drop_hotbar(0, false).unwrap();
        assert_eq!(drop.id >> 32, 3);
        assert_eq!(scene.drops_snapshot().len(), 1);
        assert_eq!(scene.drops_snapshot()[0].id, drop.id);

        let mut other = block_test_scene();
        assert!(other.add_drop(drop.clone()));
        assert!(!other.add_drop(drop.clone()), "duplicate ids are ignored");
        assert_eq!(other.drops_snapshot().len(), 1);
        assert!(other.remove_drop(drop.id));
        assert!(other.drops_snapshot().is_empty());

        scene.drops[0].age = DROP_PICKUP_DELAY;
        let position = scene.drops[0].position;
        scene.player = Player::new(position - Vec3::Y * 0.9, 0.0, 0.0);
        scene.step(Movement::default(), 0.1);
        assert_eq!(scene.take_removed_drops(), vec![drop.id]);
        assert!(scene.take_removed_drops().is_empty());
    }

    #[test]
    fn dropped_items_use_their_own_models() {
        let mut scene = block_test_scene();
        scene.items.collect_item(Item::Pickaxe(Pickaxe::Wood));
        scene.drop_hotbar(0, false);
        let mesh = scene.drop_mesh();
        let source = Item::Pickaxe(Pickaxe::Wood).cached_mesh();
        assert_eq!(mesh.vertices.len(), source.vertices.len());
        assert_eq!(mesh.indices.len(), source.indices.len());

        let mut scene = block_test_scene();
        scene.items.collect_item(Item::Rifle);
        scene.drop_hotbar(0, false);
        assert!(scene.drop_mesh().indices.is_empty());
        let (vertices, indices) = scene.weapon_drop_mesh();
        assert!(vertices.len() > 20_000);
        assert_eq!(indices.len(), rifle_model().indices.len());
    }

    #[test]
    fn dropped_items_are_smaller() {
        let mut scene = block_test_scene();
        scene.items.collect_item(Item::Block(Block::Stone));
        scene.drop_hotbar(0, false);
        let mesh = scene.drop_mesh();
        let (min, max) = mesh.bounds().unwrap();
        assert!((max - min).max_element() <= 0.37, "{min:?} {max:?}");
    }

    #[test]
    fn dropped_rifle_is_twice_as_large() {
        let mut scene = block_test_scene();
        scene.items.collect_item(Item::Rifle);
        scene.drop_hotbar(0, false);
        let (vertices, _) = scene.weapon_drop_mesh();
        let mut min = Vec3::from_array(vertices[0].position);
        let mut max = min;
        for vertex in &vertices[1..] {
            let position = Vec3::from_array(vertex.position);
            min = min.min(position);
            max = max.max(position);
        }
        let size = (max - min).max_element();
        assert!((size - DROP_RIFLE_SIZE).abs() < 0.01, "{size}");
    }

    #[test]
    fn dropped_items_rest_on_solid_voxels() {
        let mut world = VoxelWorld::new(IVec3::splat(6));
        for x in 0..6 {
            for z in 0..6 {
                world.set(ivec3(x, 0, z), Block::Stone);
            }
        }
        let mut scene = Scene::new(world, Player::new(vec3(0.5, 5.0, 0.5), 0.0, 0.0));
        scene.drops.push(DroppedItem {
            id: 1,
            position: vec3(2.5, 4.0, 2.5),
            velocity: Vec3::Y * -80.0,
            stack: Stack {
                item: Item::Block(Block::Dirt),
                count: 1,
            },
            age: 0.0,
        });

        let dt = 1.0 / 120.0;
        for _ in 0..300 {
            scene.step(Movement::default(), dt);
        }
        assert_eq!(scene.drops.len(), 1);
        assert!(
            (scene.drops[0].position.y - 1.0).abs() < 0.01,
            "{:?}",
            scene.drops[0].position
        );
        assert_eq!(scene.drops[0].velocity.y, 0.0);
    }

    #[test]
    fn survival_worlds_start_with_a_wooden_pickaxe() {
        let scene = Scene::for_world(&WorldSettings {
            name: "Тест".into(),
            terrain: Terrain::Flat,
            mode: GameMode::Survival,
            multiplayer: false,
        });
        assert_eq!(
            scene.items.hotbar(0).unwrap().item,
            Item::Pickaxe(Pickaxe::Wood)
        );
    }

    #[test]
    fn pickaxes_break_stone_faster_by_tier() {
        let dt = 0.125;
        let attack = || BlockControls {
            attack_held: true,
            ..BlockControls::default()
        };
        for (pickaxe, expected_steps) in [
            (Pickaxe::Wood, 26),
            (Pickaxe::Stone, 21),
            (Pickaxe::Iron, 15),
        ] {
            let mut scene = block_test_scene();
            assert!(scene.items.collect_item(Item::Pickaxe(pickaxe)));
            let cell = scene.block_target(1.0).unwrap().cell;
            scene.world.set(cell, Block::Stone);
            let target = scene.block_target(1.0);

            let broken_at = (0..=80).find(|_| scene.interact(target, attack(), dt).changed);
            assert!(
                broken_at
                    .is_some_and(|step| (expected_steps - 1..=expected_steps + 1).contains(&step)),
                "{pickaxe:?}: {broken_at:?}"
            );
        }
    }

    #[test]
    fn creative_blocks_are_unlimited_and_placement_checks_player_collision() {
        let mut scene = block_test_scene();
        assert!(scene.toggle_admin());
        scene.items.choose_creative(0, Item::Block(Block::Wood));
        let attack = || BlockControls {
            attack_pressed: true,
            ..BlockControls::default()
        };
        let place = || BlockControls {
            place_pressed: true,
            ..BlockControls::default()
        };
        let dt = 0.01;
        assert!(
            scene
                .interact(scene.block_target(1.0), attack(), dt)
                .changed
        );
        assert_eq!(scene.world.get(ivec3(2, 2, 2)), Block::Air);
        assert!(scene.interact(scene.block_target(1.0), place(), dt).changed);
        assert!(scene.interact(scene.block_target(1.0), place(), dt).changed);
        assert!(!scene.interact(scene.block_target(1.0), place(), dt).changed);
        assert_eq!(scene.world.get(ivec3(2, 2, 4)), Block::Air);
        assert_eq!(scene.items.hotbar(0).unwrap().count, 64);

        assert!(!scene.toggle_admin());
        // Items taken in creative/admin mode should remain in survival mode.
        assert_eq!(
            scene.items.hotbar(0).unwrap().item,
            Item::Block(Block::Wood)
        );
        assert_eq!(scene.items.hotbar(0).unwrap().count, 64);
    }

    #[test]
    fn admin_survives_the_lethal_platform_and_returns_from_the_void() {
        let mut scene = Scene::demo();
        let dt = 1.0 / 120.0;
        assert!(scene.toggle_admin());
        let backwards = Movement {
            direction: -Vec2::Y,
            ..Movement::default()
        };
        for _ in 0..720 {
            assert!(!matches!(
                scene.step(backwards, dt),
                Some(PlayerEvent::Hurt(_) | PlayerEvent::Died)
            ));
        }
        assert_eq!(scene.vitals().health(), MAX_HEALTH);
        assert_eq!(scene.vitals().hunger(), MAX_HUNGER);

        scene
            .player
            .return_to(SPAWN_FEET.with_y(VOID_HEIGHT - 1.0), 0.0, 0.0);
        assert!(scene.step(Movement::default(), dt).is_none());
        assert_eq!(
            scene
                .player_view(Perspective::FirstPerson, 1.0, 1.6)
                .position,
            SPAWN_FEET
        );
    }
}
