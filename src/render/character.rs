use bytemuck::{Pod, Zeroable};
use glam::{Vec3, vec3};

use crate::{
    appearance::{Appearance, Hairstyle},
    character::{Joint, SHIN_LENGTH, SLEEVE_LENGTH, THIGH_LENGTH},
};

pub const ATTRIBUTES: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Uint32];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct CharacterVertex {
    position: [f32; 3],
    normal: [f32; 3],
    color: [f32; 3],
    joint: u32,
}

#[derive(Default)]
pub struct CharacterMesh {
    pub vertices: Vec<CharacterVertex>,
    pub indices: Vec<u32>,
    pub hands_start: u32,
}

const HAIR: u32 = 0x47332D;

impl CharacterMesh {
    pub fn explorer(appearance: Appearance) -> Self {
        let (trousers, shorts) = appearance.trousers();
        let (shoes, shoe_height) = appearance.shoes();
        let (shirt, short_sleeves) = appearance.shirt();
        let skin = appearance.skin();
        let skin_shadow = shade(skin, 0.90);
        let mut mesh = Self::default();
        mesh.parts(
            Joint::Hips,
            &[(
                vec3(0.0, 0.012, 0.006),
                vec3(0.383, 0.137, 0.253),
                0.030,
                trousers,
            )],
        );
        mesh.parts(
            Joint::Chest,
            &[
                (
                    vec3(0.0, 0.253, 0.011),
                    vec3(0.438, 0.540, 0.295),
                    0.042,
                    shirt,
                ),
                (
                    vec3(0.0, 0.566, 0.001),
                    vec3(0.163, 0.155, 0.150),
                    0.027,
                    skin,
                ),
            ],
        );

        mesh.parts(
            Joint::Head,
            &[
                (
                    vec3(0.0, 0.217, -0.010),
                    vec3(0.421, 0.375, 0.378),
                    0.053,
                    skin,
                ),
                (
                    vec3(0.0, 0.189, -0.208),
                    vec3(0.057, 0.060, 0.033),
                    0.009,
                    skin_shadow,
                ),
                (
                    vec3(0.0, 0.123, -0.199),
                    vec3(0.078, 0.014, 0.010),
                    0.003,
                    shade(skin, 0.68),
                ),
            ],
        );
        mesh.hair(appearance.hair());

        for (index, side) in [-1.0, 1.0].into_iter().enumerate() {
            mesh.parts(
                Joint::Head,
                &[
                    (
                        vec3(side * 0.204, 0.195, 0.004),
                        vec3(0.066, 0.109, 0.098),
                        0.018,
                        skin_shadow,
                    ),
                    (
                        vec3(side * 0.095, 0.263, -0.201),
                        vec3(0.089, 0.018, 0.012),
                        0.003,
                        HAIR,
                    ),
                    (
                        vec3(side * 0.092, 0.224, -0.200),
                        vec3(0.087, 0.037, 0.012),
                        0.002,
                        0xF3DFC6,
                    ),
                    (
                        vec3(side * 0.083, 0.222, -0.207),
                        vec3(0.037, 0.034, 0.009),
                        0.002,
                        0x284951,
                    ),
                    (
                        vec3(side * 0.083 - 0.008, 0.229, -0.212),
                        vec3(0.011, 0.010, 0.006),
                        0.001,
                        0xDAECE5,
                    ),
                ],
            );

            let [thigh, shin, foot] = Joint::LEGS[index];
            let thigh_height = if shorts { 0.258 } else { 0.407 };
            mesh.parts(
                thigh,
                &[(
                    vec3(
                        0.0,
                        0.024 - THIGH_LENGTH * 0.5 + (0.407 - thigh_height) * 0.5,
                        0.002,
                    ),
                    vec3(0.181, thigh_height, 0.202),
                    0.035,
                    trousers,
                )],
            );
            if shorts {
                mesh.parts(
                    thigh,
                    &[(
                        vec3(0.0, -0.281, 0.001),
                        vec3(0.147, 0.164, 0.164),
                        0.027,
                        skin,
                    )],
                );
            }
            mesh.parts(
                shin,
                &[(
                    vec3(0.0, 0.010 - SHIN_LENGTH * 0.5, 0.0),
                    vec3(0.160, SHIN_LENGTH + 0.060, 0.167),
                    0.028,
                    if shorts { skin } else { trousers },
                )],
            );
            mesh.parts(
                foot,
                &[(
                    vec3(0.0, -0.095 + shoe_height * 0.5, -0.055),
                    vec3(0.184, shoe_height, 0.290),
                    0.026,
                    shoes,
                )],
            );
        }

        // The first-person pass draws this same arm geometry, with camera-relative joints.
        mesh.hands_start = mesh.indices.len() as u32;
        for (index, side) in [-1.0, 1.0].into_iter().enumerate() {
            let [sleeve, forearm] = Joint::ARMS[index];
            let sleeve_height = if short_sleeves {
                0.151
            } else {
                SLEEVE_LENGTH + 0.076
            };
            mesh.parts(
                sleeve,
                &[(
                    vec3(0.0, 0.060 - sleeve_height * 0.5, 0.0),
                    vec3(0.188, sleeve_height, 0.188),
                    0.033,
                    shirt,
                )],
            );
            if short_sleeves {
                mesh.parts(
                    sleeve,
                    &[(
                        vec3(0.0, -0.177, 0.0),
                        vec3(0.157, 0.207, 0.163),
                        0.029,
                        skin,
                    )],
                );
            }
            mesh.parts(
                forearm,
                &[
                    (
                        vec3(0.0, -0.077, 0.0),
                        vec3(0.158, 0.212, 0.166),
                        0.030,
                        if short_sleeves { skin } else { shirt },
                    ),
                    (
                        vec3(0.0, -0.232, -0.003),
                        vec3(0.144, 0.126, 0.147),
                        0.023,
                        skin,
                    ),
                    (
                        vec3(-side * 0.071, -0.219, -0.025),
                        vec3(0.060, 0.080, 0.072),
                        0.017,
                        shade(skin, 0.95),
                    ),
                ],
            );
        }
        mesh
    }

    fn hair(&mut self, style: Hairstyle) {
        let parts: &[(Vec3, Vec3, f32, u32)] = match style {
            Hairstyle::Fringe => &[
                (
                    vec3(0.0, 0.378, 0.002),
                    vec3(0.449, 0.127, 0.401),
                    0.038,
                    HAIR,
                ),
                (
                    vec3(0.0, 0.259, 0.132),
                    vec3(0.429, 0.219, 0.143),
                    0.035,
                    HAIR,
                ),
                (
                    vec3(-0.115, 0.330, -0.174),
                    vec3(0.220, 0.088, 0.091),
                    0.021,
                    HAIR,
                ),
                (
                    vec3(-0.165, 0.303, -0.178),
                    vec3(0.093, 0.075, 0.060),
                    0.016,
                    0x533931,
                ),
                (
                    vec3(-0.059, 0.418, -0.057),
                    vec3(0.241, 0.051, 0.234),
                    0.013,
                    0x533b31,
                ),
                (
                    vec3(-0.196, 0.263, -0.111),
                    vec3(0.047, 0.100, 0.096),
                    0.012,
                    HAIR,
                ),
                (
                    vec3(0.196, 0.263, -0.111),
                    vec3(0.047, 0.100, 0.096),
                    0.012,
                    HAIR,
                ),
            ],
            Hairstyle::Spiky => &[
                (
                    vec3(0.0, 0.385, 0.002),
                    vec3(0.423, 0.081, 0.361),
                    0.026,
                    HAIR,
                ),
                (
                    vec3(-0.115, 0.426, -0.041),
                    vec3(0.129, 0.119, 0.219),
                    0.040,
                    0x553d31,
                ),
                (
                    vec3(0.016, 0.449, -0.038),
                    vec3(0.151, 0.144, 0.242),
                    0.054,
                    HAIR,
                ),
                (
                    vec3(0.132, 0.421, 0.023),
                    vec3(0.116, 0.104, 0.220),
                    0.039,
                    0x50392d,
                ),
            ],
            Hairstyle::Bob => &[
                (
                    vec3(0.0, 0.380, 0.008),
                    vec3(0.474, 0.134, 0.415),
                    0.052,
                    HAIR,
                ),
                (
                    vec3(0.0, 0.207, 0.144),
                    vec3(0.459, 0.378, 0.164),
                    0.044,
                    HAIR,
                ),
                (
                    vec3(-0.205, 0.203, -0.016),
                    vec3(0.118, 0.342, 0.293),
                    0.028,
                    0x53392f,
                ),
                (
                    vec3(0.205, 0.203, -0.016),
                    vec3(0.118, 0.342, 0.293),
                    0.028,
                    0x53392f,
                ),
                (
                    vec3(0.0, 0.320, -0.181),
                    vec3(0.399, 0.088, 0.079),
                    0.020,
                    HAIR,
                ),
            ],
            Hairstyle::Shaved => &[],
        };
        self.parts(Joint::Head, parts);
    }

    fn parts(&mut self, joint: Joint, parts: &[(Vec3, Vec3, f32, u32)]) {
        for &(center, size, bevel, color) in parts {
            let half = size * 0.5;
            let bevel = bevel.min(half.min_element() * 0.85);
            let inset = bevel * 0.65;
            let rings = [
                ring(-half.y, half.x - inset, half.z - inset, bevel * 0.53),
                ring(-half.y + bevel, half.x, half.z, bevel),
                ring(half.y - bevel, half.x, half.z, bevel),
                ring(half.y, half.x - inset, half.z - inset, bevel * 0.53),
            ]
            .map(|ring| ring.map(|point| point + center));
            let color = [
                ((color >> 16) & 255) as f32,
                ((color >> 8) & 255) as f32,
                (color & 255) as f32,
            ]
            .map(|channel| channel / 255.0);

            for pair in rings.windows(2) {
                let lower = pair[0];
                let upper = pair[1];
                for index in 0..lower.len() {
                    let next = (index + 1) % lower.len();
                    self.face(
                        &[lower[index], upper[index], upper[next], lower[next]],
                        joint,
                        color,
                    );
                }
            }
            self.face(&rings[0], joint, color);
            let mut top = rings[3];
            top.reverse();
            self.face(&top, joint, color);
        }
    }

    fn face(&mut self, corners: &[Vec3], joint: Joint, color: [f32; 3]) {
        let normal = (corners[1] - corners[0])
            .cross(corners[2] - corners[0])
            .normalize()
            .to_array();
        let base = self.vertices.len() as u32;
        self.vertices
            .extend(corners.iter().map(|corner| CharacterVertex {
                position: corner.to_array(),
                normal,
                color,
                joint: joint as u32,
            }));
        for index in 1..corners.len() as u32 - 1 {
            self.indices.extend([base, base + index, base + index + 1]);
        }
    }
}

fn shade(color: u32, amount: f32) -> u32 {
    let [_, r, g, b] = color.to_be_bytes();
    let scale = |channel| (f32::from(channel) * amount).round() as u8;
    u32::from_be_bytes([0, scale(r), scale(g), scale(b)])
}

fn ring(y: f32, x: f32, z: f32, corner: f32) -> [Vec3; 8] {
    [
        vec3(-x + corner, y, -z),
        vec3(x - corner, y, -z),
        vec3(x, y, -z + corner),
        vec3(x, y, z - corner),
        vec3(x - corner, y, z),
        vec3(-x + corner, y, z),
        vec3(-x, y, z - corner),
        vec3(-x, y, -z + corner),
    ]
}
