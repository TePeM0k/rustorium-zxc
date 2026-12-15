use glam::vec3;
use serde::{Deserialize, Serialize};

use crate::voxel::{Block, Material, Mesh};

/// Pickaxes finish stone in 80% of the usual time, i.e. they are 20% faster.
pub const PICKAXE_TIME_FACTOR: f32 = 0.8;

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
        mesh.add_box(vec3(0.45, 0.0, 0.45), vec3(0.55, 0.74, 0.55), handle);
        mesh.add_box(
            vec3(0.10, 0.72, 0.42),
            vec3(0.90, 0.86, 0.58),
            self.material(),
        );
        mesh.add_box(
            vec3(0.04, 0.76, 0.46),
            vec3(0.20, 0.88, 0.54),
            self.material(),
        );
        mesh.add_box(
            vec3(0.80, 0.76, 0.46),
            vec3(0.96, 0.88, 0.54),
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

    pub fn can_mine(self, block: Block) -> bool {
        match self {
            Self::Pickaxe(_) => true,
            _ => block != Block::Stone,
        }
    }

    pub fn mining_time(self, block: Block) -> f32 {
        match self {
            Self::Pickaxe(_) if block == Block::Stone => block.break_time() * PICKAXE_TIME_FACTOR,
            _ => block.break_time(),
        }
    }

    pub fn mesh(self) -> Mesh {
        match self {
            Self::Block(block) => block.mesh(),
            Self::Pickaxe(pickaxe) => pickaxe.mesh(),
            Self::Rifle => Mesh::default(),
        }
    }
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
        for pickaxe in Pickaxe::ALL {
            let item = Item::Pickaxe(pickaxe);
            assert_eq!(item.mining_time(Block::Stone), 6.0);
            assert_eq!(item.mining_time(Block::Wood), Block::Wood.break_time());
        }
        assert_eq!(Item::Block(Block::Stone).mining_time(Block::Stone), 7.5);
    }
}
