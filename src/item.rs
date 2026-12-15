use std::sync::OnceLock;

use glam::vec3;
use serde::{Deserialize, Serialize};

use crate::{
    voxel::{Block, Material, Mesh, Vertex},
    weapon,
};

pub const BLOCK_STACK_LIMIT: u8 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum Pickaxe {
    #[serde(rename = "WoodPickaxe")]
    Wood,
    #[serde(rename = "StonePickaxe")]
    Stone,
    #[serde(rename = "IronPickaxe")]
    Iron,
}

impl Pickaxe {
    pub const ALL: [Self; 3] = [Self::Wood, Self::Stone, Self::Iron];

    pub fn name(self) -> &'static str {
        match self {
            Self::Wood => "Деревянная кирка",
            Self::Stone => "Каменная кирка",
            Self::Iron => "Железная кирка",
        }
    }

    pub fn head_color(self) -> u32 {
        match self {
            Self::Wood => 0xba8a57,
            Self::Stone => 0x9aa4a8,
            Self::Iron => 0xd9dee2,
        }
    }

    /// Stone mining time relative to bare hands. Pickaxes are twice as fast as before.
    pub fn time_factor(self) -> f32 {
        match self {
            Self::Wood => 0.425,
            Self::Stone => 0.35,
            Self::Iron => 0.25,
        }
    }

    fn material(self) -> Material {
        match self {
            Self::Wood => Material::Bark,
            Self::Stone => Material::Stone,
            Self::Iron => Material::Iron,
        }
    }

    pub fn mesh(self) -> Mesh {
        let mut mesh = Mesh::default();
        let handle = Material::Bark;
        // Long shaft so the fist clearly closes around the handle, with the head well clear
        // of the hand. Model spans Y 0..1.29, X 0.06..0.94, centred on XZ 0.5.
        mesh.add_box(vec3(0.455, 0.0, 0.455), vec3(0.545, 1.15, 0.545), handle);
        mesh.add_box(
            vec3(0.24, 1.13, 0.42),
            vec3(0.76, 1.29, 0.58),
            self.material(),
        );
        mesh.add_box(
            vec3(0.06, 1.17, 0.46),
            vec3(0.24, 1.29, 0.54),
            self.material(),
        );
        mesh.add_box(
            vec3(0.76, 1.17, 0.46),
            vec3(0.94, 1.29, 0.54),
            self.material(),
        );
        mesh
    }
}

/// A slot item: either a placeable block, a tool, or the rifle.
///
/// Serialized as a bare variant name, so old inventories that store blocks keep working.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Block(Block),
    Pickaxe(Pickaxe),
    Rifle,
}

impl Serialize for Item {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Block(block) => block.serialize(serializer),
            Self::Pickaxe(pickaxe) => pickaxe.serialize(serializer),
            Self::Rifle => serializer.serialize_str("A545"),
        }
    }
}

impl<'de> Deserialize<'de> for Item {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Saved {
            Block(Block),
            Pickaxe(Pickaxe),
            Rifle(RifleName),
        }

        #[derive(Deserialize)]
        enum RifleName {
            #[serde(rename = "A545")]
            A545,
        }

        Ok(match Saved::deserialize(deserializer)? {
            Saved::Block(block) => Self::Block(block),
            Saved::Pickaxe(pickaxe) => Self::Pickaxe(pickaxe),
            Saved::Rifle(RifleName::A545) => Self::Rifle,
        })
    }
}

impl Item {
    pub const ALL: [Self; 10] = [
        Self::Block(Block::Grass),
        Self::Block(Block::Dirt),
        Self::Block(Block::Gravel),
        Self::Block(Block::Wood),
        Self::Block(Block::Leaves),
        Self::Block(Block::Stone),
        Self::Pickaxe(Pickaxe::ALL[0]),
        Self::Pickaxe(Pickaxe::ALL[1]),
        Self::Pickaxe(Pickaxe::ALL[2]),
        Self::Rifle,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Block(block) => block.name(),
            Self::Pickaxe(pickaxe) => pickaxe.name(),
            Self::Rifle => "A-545",
        }
    }

    pub fn block(self) -> Option<Block> {
        match self {
            Self::Block(block) => Some(block),
            Self::Pickaxe(_) | Self::Rifle => None,
        }
    }

    pub fn is_rifle(self) -> bool {
        self == Self::Rifle
    }

    pub fn is_valid(self) -> bool {
        self != Self::Block(Block::Air)
    }

    pub fn stack_limit(self) -> u8 {
        match self {
            Self::Block(_) => BLOCK_STACK_LIMIT,
            Self::Pickaxe(_) | Self::Rifle => 1,
        }
    }

    pub fn can_mine(self, block: Block) -> bool {
        match self {
            Self::Pickaxe(_) => true,
            _ => block != Block::Stone,
        }
    }

    pub fn mining_time(self, block: Block) -> f32 {
        match self {
            Self::Pickaxe(pickaxe) if block == Block::Stone => {
                block.break_time() * pickaxe.time_factor()
            }
            _ => block.break_time(),
        }
    }

    pub fn mesh(self) -> Mesh {
        match self {
            Self::Block(block) => block.mesh(),
            Self::Pickaxe(pickaxe) => pickaxe.mesh(),
            Self::Rifle => rifle_mesh().clone(),
        }
    }

    /// Cached meshes used for dropped items so the weapon asset is parsed only once.
    pub fn cached_mesh(self) -> &'static Mesh {
        static MESHES: OnceLock<Vec<Mesh>> = OnceLock::new();
        let meshes =
            MESHES.get_or_init(|| Self::ALL.iter().map(|item| item.build_mesh()).collect());
        &meshes[self.position_in_all()]
    }

    fn build_mesh(self) -> Mesh {
        match self {
            Self::Block(block) => block.mesh(),
            Self::Pickaxe(pickaxe) => pickaxe.mesh(),
            Self::Rifle => rifle_mesh().clone(),
        }
    }

    fn position_in_all(self) -> usize {
        Self::ALL
            .iter()
            .position(|&item| item == self)
            .expect("item is in Item::ALL")
    }
}

pub fn rifle_model() -> &'static weapon::WeaponModel {
    static RIFLE: OnceLock<weapon::WeaponModel> = OnceLock::new();
    RIFLE.get_or_init(|| match weapon::a545() {
        Ok(model) => model,
        Err(error) => {
            eprintln!("Rustorium rifle mesh: {error}");
            weapon::WeaponModel {
                vertices: Vec::new(),
                indices: Vec::new(),
                diffuse: weapon::TextureImage {
                    width: 1,
                    height: 1,
                    pixels: vec![0; 4],
                },
                normal: weapon::TextureImage {
                    width: 1,
                    height: 1,
                    pixels: vec![128, 128, 255, 255],
                },
                specular: weapon::TextureImage {
                    width: 1,
                    height: 1,
                    pixels: vec![0; 4],
                },
            }
        }
    })
}

fn rifle_mesh() -> &'static Mesh {
    static RIFLE: OnceLock<Mesh> = OnceLock::new();
    RIFLE.get_or_init(|| {
        let model = rifle_model();
        let mut mesh = Mesh::default();
        mesh.vertices = model
            .vertices
            .iter()
            .map(|vertex| Vertex {
                position: vertex.position,
                normal: vertex.normal,
                uv: vertex.uv,
                light: 1.0,
                material: Material::Iron as u32,
            })
            .collect();
        mesh.indices = model.indices.clone();
        mesh
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_serialize_as_bare_names() {
        assert_eq!(
            serde_json::to_string(&Item::Block(Block::Wood)).unwrap(),
            "\"Wood\""
        );
        assert_eq!(
            serde_json::from_str::<Item>("\"Wood\"").unwrap(),
            Item::Block(Block::Wood)
        );
        assert_eq!(
            serde_json::to_string(&Item::Pickaxe(Pickaxe::Iron)).unwrap(),
            "\"IronPickaxe\""
        );
        assert_eq!(
            serde_json::from_str::<Item>("\"IronPickaxe\"").unwrap(),
            Item::Pickaxe(Pickaxe::Iron)
        );
        assert_eq!(serde_json::to_string(&Item::Rifle).unwrap(), "\"A545\"");
        assert_eq!(
            serde_json::from_str::<Item>("\"A545\"").unwrap(),
            Item::Rifle
        );
    }

    #[test]
    fn only_pickaxes_can_mine_stone() {
        assert!(Item::Pickaxe(Pickaxe::Wood).can_mine(Block::Stone));
        assert!(!Item::Block(Block::Wood).can_mine(Block::Stone));
        assert!(Item::Block(Block::Wood).can_mine(Block::Dirt));
        assert!(!Item::Rifle.can_mine(Block::Stone));
    }

    #[test]
    fn pickaxes_mine_stone_faster_but_keep_other_blocks_unchanged() {
        for (pickaxe, multiplier) in [
            (Pickaxe::Wood, 0.425),
            (Pickaxe::Stone, 0.35),
            (Pickaxe::Iron, 0.25),
        ] {
            let item = Item::Pickaxe(pickaxe);
            assert_eq!(item.mining_time(Block::Stone), 7.5 * multiplier);
            assert_eq!(item.mining_time(Block::Wood), Block::Wood.break_time());
        }
        assert_eq!(Item::Block(Block::Stone).mining_time(Block::Stone), 7.5);
    }

    #[test]
    fn tools_and_rifles_only_take_one_slot() {
        for pickaxe in Pickaxe::ALL {
            assert_eq!(Item::Pickaxe(pickaxe).stack_limit(), 1);
        }
        assert_eq!(Item::Rifle.stack_limit(), 1);
        assert_eq!(Item::Block(Block::Wood).stack_limit(), BLOCK_STACK_LIMIT);
    }
}
