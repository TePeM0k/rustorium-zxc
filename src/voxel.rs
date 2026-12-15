use bytemuck::{Pod, Zeroable};
use glam::{ivec3, IVec3, Mat4, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum Block {
    Air,
    Grass,
    Dirt,
    Stone,
    Wood,
    Leaves,
    Gravel,
}

// Keep the material IDs in sync with the palette in render/world.wgsl.
#[repr(u32)]
#[derive(Clone, Copy)]
pub enum Material {
    GrassTop = 0,
    GrassSide = 1,
    Dirt = 2,
    Stone = 3,
    Bark = 4,
    WoodEnd = 5,
    Leaves = 6,
    Gravel = 7,
    Iron = 8,
}

impl Block {
    pub fn name(self) -> &'static str {
        match self {
            Self::Air => "Воздух",
            Self::Grass => "Дёрн",
            Self::Dirt => "Земля",
            Self::Stone => "Камень",
            Self::Wood => "Дерево",
            Self::Leaves => "Листва",
            Self::Gravel => "Гравий",
        }
    }

    pub fn break_time(self) -> f32 {
        match self {
            Self::Air => 0.0,
            Self::Leaves => 0.19,
            Self::Dirt => 0.35,
            Self::Grass | Self::Gravel => 0.45,
            Self::Wood => 2.5,
            Self::Stone => 7.5,
        }
    }

    pub fn icon_colors(self) -> [u32; 3] {
        match self {
            Self::Air => [0; 3],
            Self::Grass => [0x8eaf54, 0x88613f, 0x61432c],
            Self::Dirt => [0xa77b55, 0x88613f, 0x61432c],
            Self::Stone => [0xa1a9ac, 0x7e8c93, 0x56666e],
            Self::Wood => [0xd3a674, 0x956a42, 0x6c492f],
            Self::Leaves => [0x79a956, 0x5a8945, 0x3d6638],
            Self::Gravel => [0xc3b599, 0xa4967e, 0x82735e],
        }
    }

    pub fn mesh(self) -> Mesh {
        let mut world = VoxelWorld::new(IVec3::ONE);
        world.set(IVec3::ZERO, self);
        world.mesh()
    }

    fn material(self, normal: IVec3) -> Material {
        match self {
            Self::Air => unreachable!("air has no faces"),
            Self::Grass if normal.y == 1 => Material::GrassTop,
            Self::Grass if normal.y == 0 => Material::GrassSide,
            Self::Grass | Self::Dirt => Material::Dirt,
            Self::Stone => Material::Stone,
            Self::Wood if normal.y != 0 => Material::WoodEnd,
            Self::Wood => Material::Bark,
            Self::Leaves => Material::Leaves,
            Self::Gravel => Material::Gravel,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockHit {
    pub cell: IVec3,
    pub normal: IVec3,
    pub block: Block,
    /// Distance from the ray origin to the entered face.
    pub distance: f32,
}

pub struct VoxelWorld {
    size: IVec3,
    blocks: Vec<Block>,
}

impl VoxelWorld {
    pub fn new(size: IVec3) -> Self {
        assert!(size.cmpgt(IVec3::ZERO).all());
        let volume = size.x as usize * size.y as usize * size.z as usize;
        Self {
            size,
            blocks: vec![Block::Air; volume],
        }
    }

    fn index(&self, cell: IVec3) -> Option<usize> {
        if cell.cmplt(IVec3::ZERO).any() || cell.cmpge(self.size).any() {
            return None;
        }
        Some(
            (cell.z as usize * self.size.y as usize + cell.y as usize) * self.size.x as usize
                + cell.x as usize,
        )
    }

    pub fn get(&self, cell: IVec3) -> Block {
        self.index(cell)
            .map_or(Block::Air, |index| self.blocks[index])
    }

    pub fn contains(&self, cell: IVec3) -> bool {
        self.index(cell).is_some()
    }

    pub fn set(&mut self, cell: IVec3, block: Block) {
        let index = self.index(cell).expect("block is inside the voxel world");
        self.blocks[index] = block;
    }

    pub fn is_solid(&self, cell: IVec3) -> bool {
        self.get(cell) != Block::Air
    }

    pub fn raycast(&self, origin: Vec3, direction: Vec3, reach: f32) -> Option<BlockHit> {
        let mut cell = origin.floor().as_ivec3();
        let mut step = IVec3::ZERO;
        let mut boundary = Vec3::splat(f32::INFINITY);
        let interval = direction.abs().recip();
        let fraction = origin - cell.as_vec3();
        for axis in 0..3 {
            if direction[axis] > 0.0 {
                step[axis] = 1;
                boundary[axis] = (1.0 - fraction[axis]) / direction[axis];
            } else if direction[axis] < 0.0 {
                step[axis] = -1;
                boundary[axis] = -fraction[axis] / direction[axis];
            }
        }

        let mut normal = IVec3::ZERO;
        let mut distance = 0.0;
        loop {
            let block = self.get(cell);
            if block != Block::Air {
                return Some(BlockHit {
                    cell,
                    normal,
                    block,
                    distance,
                });
            }
            let axis = boundary.min_position();
            if boundary[axis] > reach {
                return None;
            }
            distance = boundary[axis];
            cell[axis] += step[axis];
            boundary[axis] += interval[axis];
            normal = IVec3::ZERO;
            normal[axis] = -step[axis];
        }
    }

    pub fn mesh(&self) -> Mesh {
        let mut mesh = Mesh::default();
        for z in 0..self.size.z {
            for y in 0..self.size.y {
                for x in 0..self.size.x {
                    let cell = ivec3(x, y, z);
                    let block = self.get(cell);
                    if block == Block::Air {
                        continue;
                    }
                    for face in FACES {
                        if !self.is_solid(cell + face.normal) {
                            mesh.add_face(self, cell, block, face);
                        }
                    }
                }
            }
        }
        mesh
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub light: f32,
    pub material: u32,
}

#[derive(Clone, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl Mesh {
    fn add_face(&mut self, world: &VoxelWorld, cell: IVec3, block: Block, face: Face) {
        let first = self.vertices.len() as u32;
        let material = block.material(face.normal) as u32;
        let tangent_u = (face.corners[1] - face.corners[0]).abs();
        let tangent_v = (face.corners[3] - face.corners[0]).abs();
        let adjacent = cell + face.normal;
        let mut shade = [0; 4];

        for (i, corner) in face.corners.into_iter().enumerate() {
            // Sample the two touching faces and the diagonal around this corner.
            let outward = corner * 2 - IVec3::ONE;
            let u = tangent_u * outward;
            let v = tangent_v * outward;
            let side_u = world.is_solid(adjacent + u);
            let side_v = world.is_solid(adjacent + v);
            let diagonal = world.is_solid(adjacent + u + v);
            shade[i] = if side_u && side_v {
                3
            } else {
                usize::from(side_u) + usize::from(side_v) + usize::from(diagonal)
            };
            self.vertices.push(Vertex {
                position: (cell + corner).as_vec3().to_array(),
                normal: face.normal.as_vec3().to_array(),
                uv: UVS[i],
                light: [1.0, 0.87, 0.74, 0.60][shade[i]],
                material,
            });
        }

        let quad = if shade[0] + shade[2] > shade[1] + shade[3] {
            [0, 1, 3, 1, 2, 3]
        } else {
            [0, 1, 2, 0, 2, 3]
        };
        self.indices.extend(quad.map(|index| first + index));
    }

    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let first = *self.vertices.first()?;
        let mut min = Vec3::from_array(first.position);
        let mut max = min;
        for vertex in &self.vertices[1..] {
            let position = Vec3::from_array(vertex.position);
            min = min.min(position);
            max = max.max(position);
        }
        Some((min, max))
    }

    /// Appends a copy of another mesh with every vertex transformed.
    pub fn append_transformed(&mut self, source: &Mesh, transform: Mat4) {
        let normal_transform = transform.inverse().transpose();
        let offset = self.vertices.len() as u32;
        for vertex in &source.vertices {
            self.vertices.push(Vertex {
                position: transform
                    .transform_point3(Vec3::from_array(vertex.position))
                    .to_array(),
                normal: normal_transform
                    .transform_vector3(Vec3::from_array(vertex.normal))
                    .normalize()
                    .to_array(),
                uv: vertex.uv,
                light: vertex.light,
                material: vertex.material,
            });
        }
        self.indices
            .extend(source.indices.iter().map(|&index| index + offset));
    }

    /// Appends a flat-shaded cuboid in the 0..1 range, used for held tools.
    pub fn add_box(&mut self, min: Vec3, max: Vec3, material: Material) {
        for face in FACES {
            let first = self.vertices.len() as u32;
            for (index, corner) in face.corners.into_iter().enumerate() {
                self.vertices.push(Vertex {
                    position: (min + (max - min) * corner.as_vec3()).to_array(),
                    normal: face.normal.as_vec3().to_array(),
                    uv: UVS[index],
                    light: 1.0,
                    material: material as u32,
                });
            }
            self.indices
                .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
        }
    }
}

#[derive(Clone, Copy)]
struct Face {
    normal: IVec3,
    corners: [IVec3; 4],
}

const UVS: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

const FACES: [Face; 6] = [
    Face {
        normal: IVec3::X,
        corners: [
            ivec3(1, 0, 1),
            ivec3(1, 0, 0),
            ivec3(1, 1, 0),
            ivec3(1, 1, 1),
        ],
    },
    Face {
        normal: IVec3::NEG_X,
        corners: [
            ivec3(0, 0, 0),
            ivec3(0, 0, 1),
            ivec3(0, 1, 1),
            ivec3(0, 1, 0),
        ],
    },
    Face {
        normal: IVec3::Y,
        corners: [
            ivec3(0, 1, 1),
            ivec3(1, 1, 1),
            ivec3(1, 1, 0),
            ivec3(0, 1, 0),
        ],
    },
    Face {
        normal: IVec3::NEG_Y,
        corners: [
            ivec3(0, 0, 0),
            ivec3(1, 0, 0),
            ivec3(1, 0, 1),
            ivec3(0, 0, 1),
        ],
    },
    Face {
        normal: IVec3::Z,
        corners: [
            ivec3(0, 0, 1),
            ivec3(1, 0, 1),
            ivec3(1, 1, 1),
            ivec3(0, 1, 1),
        ],
    },
    Face {
        normal: IVec3::NEG_Z,
        corners: [
            ivec3(1, 0, 0),
            ivec3(0, 0, 0),
            ivec3(0, 1, 0),
            ivec3(1, 1, 0),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use glam::vec3;

    #[test]
    fn raycast_hits_the_first_block_and_reports_the_entered_face() {
        let mut world = VoxelWorld::new(IVec3::splat(6));
        world.set(ivec3(2, 2, 4), Block::Stone);
        world.set(ivec3(2, 2, 2), Block::Dirt);
        let origin = vec3(2.5, 2.5, 6.0);

        assert_eq!(world.raycast(origin, Vec3::NEG_Z, 0.9), None);
        assert_eq!(
            world.raycast(origin, Vec3::NEG_Z, 5.0),
            Some(BlockHit {
                cell: ivec3(2, 2, 4),
                normal: IVec3::Z,
                block: Block::Stone,
                distance: 1.0,
            })
        );
        assert_eq!(
            world.raycast(vec3(2.5, 2.5, 1.5), Vec3::Z, 5.0),
            Some(BlockHit {
                cell: ivec3(2, 2, 2),
                normal: IVec3::NEG_Z,
                block: Block::Dirt,
                distance: 0.5,
            })
        );
    }
}
