use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use glam::{IVec2, IVec3, Vec2, Vec3, ivec2, ivec3, vec3};
use serde::{Deserialize, Serialize};

use crate::{
    camera::Perspective,
    character::HandAnimation,
    inventory::{Items, Stack},
    item::{Item, Pickaxe},
    player::{Footstep, Movement, Player, PlayerProgress, PlayerView, Vitals},
    voxel::{Block, BlockHit, Mesh, VoxelWorld},
};

const PLATFORM_TOP: i32 = 12;
const SPAWN_FEET: Vec3 = vec3(35.5, PLATFORM_TOP as f32 + 1.0, 49.5);
const SPAWN_YAW: f32 = 0.085;
const SPAWN_PITCH: f32 = -0.13;
const FALL_TEST_PLATFORM_TOP: i32 = 1;
const VOID_HEIGHT: f32 = -16.0;
const BLOCK_REACH: f32 = 5.0;
const WORLD_SIZE: IVec3 = ivec3(80, 32, 72);

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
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

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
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

#[derive(Clone, Deserialize, Serialize)]
pub struct WorldSettings {
    pub name: String,
    pub terrain: Terrain,
    pub mode: GameMode,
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
}

#[derive(Default)]
pub struct EditResult {
    pub changed: bool,
    pub impact: Option<Block>,
    pub inventory_full: bool,
}

struct Mining {
    cell: IVec3,
    progress: f32,
}

#[derive(Clone, Copy)]
pub struct DroppedItem {
    pub position: Vec3,
    pub velocity: Vec3,
    pub stack: Stack,
    age: f32,
}

const DROP_GRAVITY: f32 = 18.0;
const DROP_PICKUP_DISTANCE: f32 = 1.4;
const DROP_LIFETIME: f32 = 300.0;

pub struct Scene {
    world: VoxelWorld,
    block_edits: BTreeMap<[i32; 3], Block>,
    player: Player,
    pub items: Items,
    hands: HandAnimation,
    mining: Option<Mining>,
    drops: Vec<DroppedItem>,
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
        )
    }

    pub fn mesh(&self) -> Mesh {
        self.world.mesh()
    }

    pub fn vitals(&self) -> Vitals {
        self.player.vitals()
    }

    pub fn look(&mut self, delta: Vec2, sensitivity: f32) {
        self.player
            .look(delta, sensitivity * (1.0 - 0.35 * self.hands.aim()));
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

    pub fn drop_hotbar(&mut self, index: usize, all: bool) {
        let Some(stack) = self.items.take_hotbar(index, all) else {
            return;
        };
        let camera = self.player.aim_camera(1.0);
        let (forward, _, _) = camera.basis();
        let position = camera.eye + forward * 0.7;
        self.drops.push(DroppedItem {
            position,
            velocity: forward * 2.5 + Vec3::Y * 2.0,
            stack,
            age: 0.0,
        });
    }

    pub fn drop_mesh(&self) -> Mesh {
        use crate::voxel::Material;

        let mut mesh = Mesh::default();
        for drop in &self.drops {
            let material = match drop.stack.item {
                Item::Block(block) => match block {
                    Block::Grass => Material::GrassTop,
                    Block::Dirt => Material::Dirt,
                    Block::Stone => Material::Stone,
                    Block::Wood => Material::WoodEnd,
                    Block::Leaves => Material::Leaves,
                    Block::Gravel => Material::Gravel,
                    Block::Air => continue,
                },
                Item::Pickaxe(_) | Item::Rifle => Material::Iron,
            };
            let radius = 0.16;
            let bob = (drop.age * 3.0).sin() * 0.04;
            let center = drop.position + Vec3::Y * bob;
            mesh.add_box(center - Vec3::splat(radius), center + Vec3::splat(radius), material);
        }
        mesh
    }

    fn step_drops(&mut self, dt: f32) {
        let feet = self.player.feet();
        let mut collected = Vec::new();
        for (index, drop) in self.drops.iter_mut().enumerate() {
            drop.age += dt;
            drop.velocity.y -= DROP_GRAVITY * dt;
            let next = drop.position + drop.velocity * dt;
            let cell = next.floor().as_ivec3();
            if self.world.is_solid(cell) {
                drop.velocity = Vec3::ZERO;
                drop.position = cell.as_vec3() + Vec3::Y;
            } else {
                drop.position = next;
            }
            if drop.age > 0.2
                && drop.position.distance(feet + Vec3::Y * 0.9) <= DROP_PICKUP_DISTANCE
            {
                let count = self.items.collect_stack(drop.stack);
                if count == drop.stack.count {
                    collected.push(index);
                } else if count > 0 {
                    drop.stack.count -= count;
                }
            }
        }
        for index in collected.into_iter().rev() {
            self.drops.remove(index);
        }
        self.drops.retain(|drop| drop.age < DROP_LIFETIME);
    }

    pub fn stop_aiming(&mut self) {
        self.hands.release_aim();
    }

    pub fn mining_progress(&self) -> f32 {
        self.mining.as_ref().map_or(0.0, |mining| mining.progress)
    }

    pub fn interact(
        &mut self,
        target: Option<BlockHit>,
        controls: BlockControls,
        elapsed: f32,
    ) -> EditResult {
        let held = self.items.hotbar(controls.slot).map(|stack| stack.item);
        self.hands
            .step(held, controls.aim_held, elapsed);
        let attack = (controls.attack_pressed || controls.attack_held) && self.hands.ready();
        if attack {
            self.hands.strike(1.0);
        }

        let mut result = EditResult::default();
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
            if admin {
                self.edit_block(hit.cell, Block::Air);
                self.stop_mining();
                result.changed = true;
                result.impact = Some(hit.block);
            } else {
                let position = hit.cell.as_vec3() + Vec3::splat(0.5);
                self.drops.push(DroppedItem {
                    position,
                    velocity: Vec3::Y * 2.0,
                    stack: Stack {
                        item: Item::Block(hit.block),
                        count: 1,
                    },
                    age: 0.0,
                });
                self.edit_block(hit.cell, Block::Air);
                self.stop_mining();
                result.changed = true;
                result.impact = Some(hit.block);
            }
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
        assert_eq!(
            scene.drops[0].stack.item,
            Item::Block(Block::Dirt)
        );
        assert!(scene.items.hotbar(0).is_none());

        scene.drops[0].age = 0.3;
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
        assert!(broken_at.is_some_and(|step| (47..=49).contains(&step)));
        assert_eq!(scene.drops[0].stack.item, Item::Block(Block::Stone));
    }

    #[test]
    fn survival_worlds_start_with_a_wooden_pickaxe() {
        let scene = Scene::for_world(&WorldSettings {
            name: "Тест".into(),
            terrain: Terrain::Flat,
            mode: GameMode::Survival,
        });
        assert_eq!(
            scene.items.hotbar(0).unwrap().item,
            Item::Pickaxe(Pickaxe::Wood)
        );
    }

    #[test]
    fn pickaxes_break_stone_in_twenty_percent_less_time() {
        use crate::item::Pickaxe;

        let dt = 0.125;
        let attack = || BlockControls {
            attack_held: true,
            ..BlockControls::default()
        };
        for pickaxe in Pickaxe::ALL {
            let mut scene = block_test_scene();
            assert!(scene.items.collect_item(Item::Pickaxe(pickaxe)));
            let cell = scene.block_target(1.0).unwrap().cell;
            scene.world.set(cell, Block::Stone);
            let target = scene.block_target(1.0);

            let broken_at = (0..=80).find(|_| scene.interact(target, attack(), dt).changed);
            assert!(
                broken_at.is_some_and(|step| (47..=49).contains(&step)),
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
        assert_eq!(scene.items.hotbar(0).unwrap().item, Item::Block(Block::Wood));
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
