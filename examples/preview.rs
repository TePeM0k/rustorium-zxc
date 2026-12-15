//! Throwaway preview renderer used to eyeball the A-545 asset and its in-hand transform.

#[path = "../src/weapon.rs"]
mod weapon;

use std::{fs::File, io::BufWriter, path::PathBuf};

use glam::{Mat4, Vec3, Vec4, vec3};
use weapon::{TextureImage, WeaponModel};

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
const FOV: f32 = 68.0;

struct Camera {
    view: Mat4,
    projection: Mat4,
}

impl Camera {
    fn new(eye: Vec3, target: Vec3, fov_y: f32, aspect: f32) -> Self {
        Self {
            view: Mat4::look_at_rh(eye, target, Vec3::Y),
            projection: Mat4::perspective_rh(fov_y, aspect, 0.02, 100.0),
        }
    }
}

fn main() -> anyhow::Result<()> {
    let model = weapon::a545()?;
    let output = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("preview"));
    std::fs::create_dir_all(&output)?;
    let aspect = WIDTH as f32 / HEIGHT as f32;

    let side = Camera::new(
        vec3(1.1, 0.1, -0.12),
        vec3(0.0, -0.06, -0.12),
        30f32.to_radians(),
        aspect,
    );
    render(&model, &side, Mat4::IDENTITY, None, &output.join("side.png"))?;

    let three_quarter = Camera::new(
        vec3(0.85, 0.34, 0.42),
        vec3(0.0, -0.05, -0.1),
        34f32.to_radians(),
        aspect,
    );
    render(
        &model,
        &three_quarter,
        Mat4::IDENTITY,
        None,
        &output.join("three_quarter.png"),
    )?;

    let eye = Camera::new(Vec3::ZERO, Vec3::NEG_Z, FOV.to_radians(), aspect);
    let candidates = [
        ("hip_a", vec3(0.098, -0.218, -0.336), 0.0, 0.0, 0.0),
        ("hip_b", vec3(0.110, -0.200, -0.300), 0.0, 0.0, 0.0),
        ("hip_c", vec3(0.130, -0.185, -0.285), 0.0, 0.0, 0.0),
        ("aim_a", vec3(0.0, -0.043, -0.256), 0.0, 0.0, 0.0),
        ("aim_b", vec3(0.0, -0.075, -0.300), 0.0, 0.0, 0.0),
        ("aim_c", vec3(0.012, -0.075, -0.300), 0.0, 0.03, 0.05),
        ("aim_d", vec3(0.010, -0.090, -0.320), 0.0, 0.05, 0.07),
    ];
    for (name, position, pitch, yaw, roll) in candidates {
        let transform = Mat4::from_translation(position)
            * Mat4::from_euler(glam::EulerRot::YXZ, yaw, pitch, roll);
        render(
            &model,
            &eye,
            transform,
            Some(Vec3::ZERO),
            &output.join(format!("{name}.png")),
        )?;
        if name.starts_with("aim") {
            let zoom = Camera::new(
                Vec3::ZERO,
                Vec3::NEG_Z,
                (FOV * 0.57).to_radians(),
                aspect,
            );
            render(
                &model,
                &zoom,
                transform,
                Some(Vec3::ZERO),
                &output.join(format!("{name}_zoom.png")),
            )?;
        }
    }

    // Spectator view of the first-person hold, with the eye marked by a cross.
    let spectator = Camera::new(
        vec3(0.55, 0.16, 0.30),
        vec3(0.02, -0.20, -0.45),
        50f32.to_radians(),
        aspect,
    );
    render(
        &model,
        &spectator,
        Mat4::from_translation(vec3(0.130, -0.185, -0.285)),
        Some(Vec3::ZERO),
        &output.join("hold_hip_spectator.png"),
    )?;
    render(
        &model,
        &spectator,
        Mat4::from_translation(vec3(0.012, -0.075, -0.300)),
        Some(Vec3::ZERO),
        &output.join("hold_aim_spectator.png"),
    )?;

    Ok(())
}

fn render(
    model: &WeaponModel,
    camera: &Camera,
    model_matrix: Mat4,
    marker: Option<Vec3>,
    path: &std::path::Path,
) -> anyhow::Result<()> {
    render_with(model, camera, model_matrix, marker, path)
}

fn render_with(
    model: &WeaponModel,
    camera: &Camera,
    model_matrix: Mat4,
    marker: Option<Vec3>,
    path: &std::path::Path,
) -> anyhow::Result<()> {
    let mut color = vec![[46u8, 52, 58]; WIDTH * HEIGHT];
    let mut depth = vec![f32::INFINITY; WIDTH * HEIGHT];
    let view_projection = camera.projection * camera.view * model_matrix;
    let sun = vec3(0.35, 0.85, 0.4).normalize();

    let mut positions = Vec::with_capacity(model.vertices.len());
    for vertex in &model.vertices {
        positions.push(view_projection * Vec4::from((Vec3::from(vertex.position), 1.0)));
    }

    for triangle in model.indices.chunks_exact(3) {
        let [a, b, c] = [triangle[0] as usize, triangle[1] as usize, triangle[2] as usize];
        let mut screen = [(0.0, 0.0, 0.0); 3];
        let mut valid = true;
        for (slot, index) in [a, b, c].into_iter().enumerate() {
            let clip = positions[index];
            if clip.w <= 0.0 {
                valid = false;
                break;
            }
            let ndc = clip.truncate() / clip.w;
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
        let min_x = screen.iter().map(|p| p.0).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
        let max_x = screen.iter().map(|p| p.0).fold(f32::MIN, f32::max).ceil().min(WIDTH as f32) as usize;
        let min_y = screen.iter().map(|p| p.1).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
        let max_y = screen.iter().map(|p| p.1).fold(f32::MIN, f32::max).ceil().min(HEIGHT as f32) as usize;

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

                let va = &model.vertices[a];
                let vb = &model.vertices[b];
                let vc = &model.vertices[c];
                let normal = vec3(
                    va.normal[0] * w0 + vb.normal[0] * w1 + vc.normal[0] * w2,
                    va.normal[1] * w0 + vb.normal[1] * w1 + vc.normal[1] * w2,
                    va.normal[2] * w0 + vb.normal[2] * w1 + vc.normal[2] * w2,
                )
                .normalize();
                let world_normal = model_matrix.transform_vector3(normal).normalize();
                let u = va.uv[0] * w0 + vb.uv[0] * w1 + vc.uv[0] * w2;
                let v = va.uv[1] * w0 + vb.uv[1] * w1 + vc.uv[1] * w2;
                let albedo = sample(&model.diffuse, u, v);
                let light = world_normal.dot(sun).max(0.0) * 0.9 + 0.55;
                color[pixel] = shade(albedo, light);
            }
        }
    }

    if let Some(marker) = marker {
        let clip = camera.projection * camera.view * marker.extend(1.0);
        if clip.w > 0.0 {
            let ndc = clip.truncate() / clip.w;
            let cx = (ndc.x * 0.5 + 0.5) * WIDTH as f32;
            let cy = (1.0 - (ndc.y * 0.5 + 0.5)) * HEIGHT as f32;
            draw_cross(&mut color, cx, cy, [255, 80, 80]);
        }
    }
    draw_cross(&mut color, WIDTH as f32 * 0.5, HEIGHT as f32 * 0.5, [255, 220, 90]);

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

fn sample(image: &TextureImage, u: f32, v: f32) -> Vec3 {
    let x = ((u.rem_euclid(1.0)) * image.width as f32) as u32 % image.width;
    let y = ((v.rem_euclid(1.0)) * image.height as f32) as u32 % image.height;
    let offset = ((y * image.width + x) * 4) as usize;
    let pixels = &image.pixels;
    vec3(
        pixels[offset] as f32 / 255.0,
        pixels[offset + 1] as f32 / 255.0,
        pixels[offset + 2] as f32 / 255.0,
    )
}

fn shade(albedo: Vec3, light: f32) -> [u8; 3] {
    let linear = Vec3::new(
        srgb_to_linear(albedo.x),
        srgb_to_linear(albedo.y),
        srgb_to_linear(albedo.z),
    ) * light;
    [
        (linear_to_srgb(linear.x) * 255.0).clamp(0.0, 255.0) as u8,
        (linear_to_srgb(linear.y) * 255.0).clamp(0.0, 255.0) as u8,
        (linear_to_srgb(linear.z) * 255.0).clamp(0.0, 255.0) as u8,
    ]
}

fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}
