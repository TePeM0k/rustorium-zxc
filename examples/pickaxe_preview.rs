//! Throwaway preview that renders the held pickaxe next to the forearm and fist, so the
//! grip can be eyeballed instead of guessed at. Run with:
//! `cargo run --example pickaxe_preview`

#[path = "../src/weapon.rs"]
mod weapon;

#[path = "../src/voxel.rs"]
mod voxel;

#[path = "../src/camera.rs"]
mod camera;

#[path = "../src/item.rs"]
mod item;

#[path = "../src/character.rs"]
mod character;

use std::{fs::File, io::BufWriter, path::PathBuf};

use glam::{vec3, Mat4, Vec3};
use voxel::{Material, Mesh};

use crate::{
    camera::{Camera, FOV_Y},
    character::{HandPose, Joint, Pose, PICKAXE_GRIP_Y},
    item::{Item, Pickaxe},
};

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;

fn main() -> anyhow::Result<()> {
    let output = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("preview_pickaxe"));
    std::fs::create_dir_all(&output)?;
    let aspect = WIDTH as f32 / HEIGHT as f32;

    let pickaxe = Item::Pickaxe(Pickaxe::Iron);
    let hands = HandPose::default().with_item(Some(pickaxe));
    let game_camera = Camera {
        eye: Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.0,
        roll: 0.0,
    };

    // First person: the arm is built from the camera.
    let joints = Pose::default().hands(game_camera, aspect, hands);
    let transform = HandPose::pickaxe_transform(&joints, true, PICKAXE_GRIP_Y);
    let (forward, _right, up) = game_camera.basis();
    let eye = Vec3::ZERO;
    let first_person = CameraRig {
        view: Mat4::look_at_rh(eye, eye + forward, up),
        projection: Mat4::perspective_rh(FOV_Y, aspect, 0.02, 100.0),
    };

    let mut scene = Scene::default();
    scene.push_pickaxe(&pickaxe.mesh(), transform);
    scene.push_arm(&joints);
    // Unmarked first-person view: what the player actually sees.
    render(&scene, &first_person, &output.join("first_person.png"))?;

    let mut marked = Scene::default();
    marked.push_pickaxe(&pickaxe.mesh(), transform);
    marked.push_arm(&joints);
    marked.push_markers(transform, PICKAXE_GRIP_Y);
    render(
        &marked,
        &first_person,
        &output.join("first_person_marked.png"),
    )?;

    // Third person: the arm is built from the body, with its own tuned angles.
    let body = Pose::default().body(Vec3::ZERO, 0.0, 0.0, hands);
    let body_transform = HandPose::pickaxe_transform(&body, false, PICKAXE_GRIP_Y);
    let body_fist = body[Joint::RightForearm as usize].transform_point3(vec3(0.0, -0.232, -0.003));
    let body_rig = CameraRig {
        view: Mat4::look_at_rh(
            body_fist + vec3(0.55, 0.15, 1.05),
            body_fist + vec3(-0.05, 0.0, -0.25),
            Vec3::Y,
        ),
        projection: Mat4::perspective_rh(45f32.to_radians(), aspect, 0.02, 100.0),
    };
    let mut body_scene = Scene::default();
    body_scene.push_pickaxe(&pickaxe.mesh(), body_transform);
    body_scene.push_arm(&body);
    render(&body_scene, &body_rig, &output.join("third_person.png"))?;

    for (label, transform) in [
        ("first_person", transform),
        ("third_person", body_transform),
    ] {
        let basis = glam::Mat3::from_mat4(transform);
        let shaft = (basis * Vec3::Y).normalize_or_zero();
        let tip = (basis * Vec3::X).normalize_or_zero();
        eprintln!(
            "{label}: shaft up {:+.3}, tip forward {:+.3}",
            shaft.dot(Vec3::Y),
            tip.dot(Vec3::NEG_Z)
        );
    }

    // Where the fist actually ended up, used to aim the spectator cameras.
    let forearm = joints[Joint::RightForearm as usize];
    let fist = forearm.transform_point3(vec3(0.0, -0.232, -0.003));
    let elbow = forearm.transform_point3(Vec3::ZERO);

    let views = [
        (
            "side",
            fist + vec3(1.15, 0.10, 0.0),
            fist + vec3(0.0, -0.02, -0.10),
        ),
        (
            "back",
            fist + vec3(-0.35, 0.35, 1.10),
            fist + vec3(0.0, -0.05, -0.20),
        ),
        (
            "front",
            fist + vec3(0.35, 0.30, -1.30),
            fist + vec3(-0.05, 0.0, 0.20),
        ),
        (
            "elbow_to_fist",
            elbow.lerp(fist, -0.6),
            fist + vec3(0.0, 0.0, -0.3),
        ),
    ];
    for (name, eye, target) in views {
        let rig = CameraRig {
            view: Mat4::look_at_rh(eye, target, Vec3::Y),
            projection: Mat4::perspective_rh(45f32.to_radians(), aspect, 0.02, 100.0),
        };
        render(&scene, &rig, &output.join(format!("{name}.png")))?;
    }

    Ok(())
}

#[derive(Clone, Copy)]
struct CameraRig {
    view: Mat4,
    projection: Mat4,
}

/// Flat-coloured triangle soup: the pickaxe, the forearm, the fist and a few markers.
#[derive(Default)]
struct Scene {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}

#[derive(Clone, Copy)]
struct Vertex {
    position: Vec3,
    normal: Vec3,
    color: [u8; 3],
}

impl Scene {
    fn push_mesh(&mut self, mesh: &Mesh, transform: Mat4) {
        let base = self.vertices.len() as u32;
        for vertex in &mesh.vertices {
            let normal = transform
                .transform_vector3(Vec3::from(vertex.normal))
                .normalize_or_zero();
            self.vertices.push(Vertex {
                position: transform.transform_point3(Vec3::from(vertex.position)),
                normal,
                color: material_color(vertex.material),
            });
        }
        self.indices
            .extend(mesh.indices.iter().map(|&index| index + base));
    }

    fn push_box(&mut self, min: Vec3, max: Vec3, material: Material, transform: Mat4) {
        let mut mesh = Mesh::default();
        mesh.add_box(min, max, material);
        self.push_mesh(&mesh, transform);
    }

    fn push_pickaxe(&mut self, mesh: &Mesh, transform: Mat4) {
        self.push_mesh(mesh, transform);
    }

    /// Forearm, fist and thumb using the same part boxes the character renderer draws, so
    /// the gap between the hand and the pick head can be judged honestly.
    fn push_arm(&mut self, joints: &[Mat4; character::Joint::COUNT]) {
        let forearm = joints[Joint::RightForearm as usize];
        let elbow = forearm.transform_point3(Vec3::ZERO);

        // Mirrors `render/character.rs`: sleeve/forearm tube, fist, then thumb.
        let parts = [
            (
                vec3(0.0, -0.077, 0.0),
                vec3(0.158, 0.212, 0.166),
                Material::Gravel,
            ),
            (
                vec3(0.0, -0.232, -0.003),
                vec3(0.144, 0.126, 0.147),
                Material::Stone,
            ),
            (
                vec3(-0.071, -0.219, -0.025),
                vec3(0.060, 0.080, 0.072),
                Material::GrassSide,
            ),
        ];
        for (center, size, material) in parts {
            self.push_box(center - size * 0.5, center + size * 0.5, material, forearm);
        }
        self.push_box(
            vec3(-0.5, -0.5, -0.5),
            vec3(0.5, 0.5, 0.5),
            Material::GrassTop,
            Mat4::from_translation(elbow) * Mat4::from_scale(Vec3::splat(0.07)),
        );
    }

    /// Marks the grip point (red) and the pick head centre (yellow).
    fn push_markers(&mut self, transform: Mat4, grip_y: f32) {
        self.push_box(
            vec3(-0.5, -0.5, -0.5),
            vec3(0.5, 0.5, 0.5),
            Material::Leaves,
            Mat4::from_translation(transform.transform_point3(vec3(0.5, grip_y, 0.5)))
                * Mat4::from_scale(Vec3::splat(0.07)),
        );
        self.push_box(
            vec3(-0.5, -0.5, -0.5),
            vec3(0.5, 0.5, 0.5),
            Material::WoodEnd,
            Mat4::from_translation(transform.transform_point3(vec3(0.5, 1.21, 0.5)))
                * Mat4::from_scale(Vec3::splat(0.07)),
        );
    }
}

fn material_color(material: u32) -> [u8; 3] {
    match material {
        m if m == Material::Bark as u32 => [154, 104, 62],
        m if m == Material::Iron as u32 => [206, 212, 218],
        m if m == Material::Gravel as u32 => [58, 96, 176],
        m if m == Material::Stone as u32 => [232, 190, 152],
        m if m == Material::GrassSide as u32 => [204, 158, 120],
        m if m == Material::GrassTop as u32 => [110, 205, 95],
        m if m == Material::Leaves as u32 => [230, 70, 70],
        m if m == Material::WoodEnd as u32 => [245, 214, 70],
        _ => [180, 180, 180],
    }
}

fn render(scene: &Scene, camera: &CameraRig, path: &std::path::Path) -> anyhow::Result<()> {
    let mut color = vec![[40u8, 44, 50]; WIDTH * HEIGHT];
    let mut depth = vec![f32::INFINITY; WIDTH * HEIGHT];
    let view_projection = camera.projection * camera.view;
    let sun = vec3(0.35, 0.85, 0.4).normalize();

    let clip: Vec<_> = scene
        .vertices
        .iter()
        .map(|vertex| view_projection * vertex.position.extend(1.0))
        .collect();

    for triangle in scene.indices.chunks_exact(3) {
        let [a, b, c] = [
            triangle[0] as usize,
            triangle[1] as usize,
            triangle[2] as usize,
        ];
        let mut screen = [(0.0f32, 0.0f32, 0.0f32); 3];
        let mut valid = true;
        for (slot, index) in [a, b, c].into_iter().enumerate() {
            let point = clip[index];
            if point.w <= 0.0 {
                valid = false;
                break;
            }
            let ndc = point.truncate() / point.w;
            screen[slot] = (
                (ndc.x * 0.5 + 0.5) * WIDTH as f32,
                (1.0 - (ndc.y * 0.5 + 0.5)) * HEIGHT as f32,
                ndc.z,
            );
        }
        if !valid {
            continue;
        }
        let area = (screen[1].0 - screen[0].0) * (screen[2].1 - screen[0].1)
            - (screen[1].1 - screen[0].1) * (screen[2].0 - screen[0].0);
        if area >= 0.0 {
            continue;
        }
        let inverse = 1.0 / area;
        let min_x = screen
            .iter()
            .map(|p| p.0)
            .fold(f32::MAX, f32::min)
            .floor()
            .max(0.0) as usize;
        let max_x = screen
            .iter()
            .map(|p| p.0)
            .fold(f32::MIN, f32::max)
            .ceil()
            .min(WIDTH as f32) as usize;
        let min_y = screen
            .iter()
            .map(|p| p.1)
            .fold(f32::MAX, f32::min)
            .floor()
            .max(0.0) as usize;
        let max_y = screen
            .iter()
            .map(|p| p.1)
            .fold(f32::MIN, f32::max)
            .ceil()
            .min(HEIGHT as f32) as usize;

        let (va, vb, vc) = (&scene.vertices[a], &scene.vertices[b], &scene.vertices[c]);
        let normal = (va.normal + vb.normal + vc.normal).normalize_or_zero();
        let light = normal.dot(sun).max(0.0) * 0.85 + 0.45;

        for y in min_y..max_y {
            for x in min_x..max_x {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let w0 = ((screen[1].0 - px) * (screen[2].1 - py)
                    - (screen[1].1 - py) * (screen[2].0 - px))
                    * inverse;
                let w1 = ((screen[2].0 - px) * (screen[0].1 - py)
                    - (screen[2].1 - py) * (screen[0].0 - px))
                    * inverse;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * screen[0].2 + w1 * screen[1].2 + w2 * screen[2].2;
                let pixel = y * WIDTH + x;
                if z >= depth[pixel] {
                    continue;
                }
                depth[pixel] = z;
                let tint = [
                    va.color[0] as f32 * w0 + vb.color[0] as f32 * w1 + vc.color[0] as f32 * w2,
                    va.color[1] as f32 * w0 + vb.color[1] as f32 * w1 + vc.color[1] as f32 * w2,
                    va.color[2] as f32 * w0 + vb.color[2] as f32 * w1 + vc.color[2] as f32 * w2,
                ];
                color[pixel] = [
                    (tint[0] * light).clamp(0.0, 255.0) as u8,
                    (tint[1] * light).clamp(0.0, 255.0) as u8,
                    (tint[2] * light).clamp(0.0, 255.0) as u8,
                ];
            }
        }
    }

    draw_cross(
        &mut color,
        WIDTH as f32 * 0.5,
        HEIGHT as f32 * 0.5,
        [255, 220, 90],
    );

    let file = File::create(path)?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), WIDTH as u32, HEIGHT as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    let mut bytes = Vec::with_capacity(WIDTH * HEIGHT * 3);
    for pixel in color {
        bytes.extend_from_slice(&pixel);
    }
    writer.write_image_data(&bytes)?;
    println!("wrote {}", path.display());
    Ok(())
}

fn draw_cross(color: &mut [[u8; 3]], cx: f32, cy: f32, rgb: [u8; 3]) {
    let cx = cx.round() as i64;
    let cy = cy.round() as i64;
    for offset in -10i64..=10 {
        for (x, y) in [(cx + offset, cy), (cx, cy + offset)] {
            if x >= 0 && y >= 0 && (x as usize) < WIDTH && (y as usize) < HEIGHT {
                color[y as usize * WIDTH + x as usize] = rgb;
            }
        }
    }
}
