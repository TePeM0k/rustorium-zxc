//! A-545 weapon asset: the OBJ model and its three textures from `models/`.
//!
//! `aek_545.obj` already contains triangles with positions, normals and UVs.
//! Duplicate helper meshes (`folded_sight`, `fp_stencil`, `bullets`) are skipped
//! because they either duplicate the deployed sight or belong to the old
//! first-person rig. The three PNG maps are embedded and decoded once.

use std::{collections::HashMap, io::Cursor};

use anyhow::{bail, ensure, Context, Result};
use bytemuck::{Pod, Zeroable};

pub const OBJ: &str = include_str!("../models/aek_545.obj");
pub const DIFFUSE: &[u8] = include_bytes!("../models/textures/aek-a545_body_diff.png");
pub const NORMAL: &[u8] = include_bytes!("../models/textures/aek-a545_body_nrm.png");
pub const SPECULAR: &[u8] = include_bytes!("../models/textures/aek-a545_body_spek.png");

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct WeaponVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

pub struct TextureImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub struct WeaponModel {
    pub vertices: Vec<WeaponVertex>,
    pub indices: Vec<u32>,
    pub diffuse: TextureImage,
    #[allow(dead_code)] // Used by the renderer, not by the thumbnail preview example.
    pub normal: TextureImage,
    #[allow(dead_code)]
    pub specular: TextureImage,
}

/// Meshes from the source asset that would fight with the parts we keep.
/// `folded_sight` duplicates the deployed rear sight at identical coordinates,
/// `fp_stencil` is a helper quad from the old first-person rig, and `bullets`
/// are internal ammunition that should not float inside the weapon.
const HIDDEN_PARTS: [&str; 3] = ["folded_sight", "fp_stencil", "bullets"];

pub fn a545() -> Result<WeaponModel> {
    let (vertices, indices) = parse_obj(OBJ).context("parse A-545 OBJ")?;
    ensure!(
        !vertices.is_empty() && !indices.is_empty(),
        "weapon is empty"
    );
    let mut normal = decode_png(NORMAL).context("decode A-545 normal map")?;
    flip_normal_green(&mut normal);
    Ok(WeaponModel {
        vertices,
        indices,
        diffuse: decode_png(DIFFUSE).context("decode A-545 diffuse map")?,
        normal,
        specular: decode_png(SPECULAR).context("decode A-545 specular map")?,
    })
}

fn parse_obj(source: &str) -> Result<(Vec<WeaponVertex>, Vec<u32>)> {
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut vertices: Vec<WeaponVertex> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut cache: HashMap<(u32, u32, u32), u32> = HashMap::new();
    let mut hidden = false;

    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix("o ") {
            hidden = HIDDEN_PARTS.contains(&name.trim());
            continue;
        }
        if line.starts_with("g ") || line.starts_with("usemtl ") || line.starts_with("s ") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("v ") {
            let values = parse_floats(rest, 3).context("parse OBJ position")?;
            positions.push([values[0], values[1], values[2]]);
        } else if let Some(rest) = line.strip_prefix("vt ") {
            let values = parse_floats(rest, 2).context("parse OBJ UV")?;
            uvs.push([values[0], values[1]]);
        } else if let Some(rest) = line.strip_prefix("vn ") {
            let values = parse_floats(rest, 3).context("parse OBJ normal")?;
            normals.push([values[0], values[1], values[2]]);
        } else if let Some(rest) = line.strip_prefix("f ") {
            if hidden {
                continue;
            }
            let mut corners = Vec::new();
            for token in rest.split_whitespace() {
                let mut parts = token.split('/');
                let position = parts.next().context("OBJ face is missing a position")?;
                let uv = parts.next().context("OBJ face is missing a UV")?;
                let normal = parts.next().context("OBJ face is missing a normal")?;
                let key = (
                    obj_index(position, positions.len())?,
                    obj_index(uv, uvs.len())?,
                    obj_index(normal, normals.len())?,
                );
                let index = *cache.entry(key).or_insert_with(|| {
                    let uv = uvs[key.1 as usize];
                    let vertex = WeaponVertex {
                        position: positions[key.0 as usize],
                        normal: normals[key.2 as usize],
                        // OBJ uses bottom-left UV origin; WebGPU samples from the top-left.
                        uv: [uv[0], 1.0 - uv[1]],
                    };
                    let index = vertices.len() as u32;
                    vertices.push(vertex);
                    index
                });
                corners.push(index);
            }
            ensure!(corners.len() >= 3, "OBJ face has fewer than three corners");
            for index in 1..corners.len() - 1 {
                indices.extend_from_slice(&[corners[0], corners[index], corners[index + 1]]);
            }
        }
    }
    Ok((vertices, indices))
}

fn parse_floats(text: &str, count: usize) -> Result<Vec<f32>> {
    let mut values = Vec::with_capacity(count);
    for token in text.split_whitespace().take(count) {
        let value: f32 = token
            .parse()
            .with_context(|| format!("invalid OBJ number {token:?}"))?;
        ensure!(value.is_finite(), "OBJ number is not finite: {token:?}");
        values.push(value);
    }
    ensure!(values.len() == count, "OBJ attribute has too few values");
    Ok(values)
}

fn obj_index(raw: &str, length: usize) -> Result<u32> {
    ensure!(!raw.is_empty(), "OBJ face has an empty attribute index");
    let value: i32 = raw
        .parse()
        .with_context(|| format!("invalid OBJ index {raw:?}"))?;
    let resolved = if value < 0 {
        length as i32 + value
    } else {
        value - 1
    };
    ensure!(
        resolved >= 0 && (resolved as usize) < length,
        "OBJ index is out of bounds: {raw:?}"
    );
    Ok(resolved as u32)
}

fn decode_png(bytes: &[u8]) -> Result<TextureImage> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().context("read PNG header")?;
    let size = reader
        .output_buffer_size()
        .context("invalid PNG dimensions")?;
    let mut buffer = vec![0; size];
    let info = reader.next_frame(&mut buffer).context("decode PNG")?;
    let data = &buffer[..info.buffer_size()];
    let pixels = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .chunks_exact(3)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),
        png::ColorType::Grayscale => data
            .iter()
            .flat_map(|&tone| [tone, tone, tone, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .chunks_exact(2)
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
            .collect(),
        png::ColorType::Indexed => bail!("PNG palette was not expanded"),
    };
    ensure!(
        pixels.len() == info.width as usize * info.height as usize * 4,
        "unexpected PNG pixel size"
    );
    Ok(TextureImage {
        width: info.width,
        height: info.height,
        pixels,
    })
}

/// The PNG in `models/textures` uses the DirectX normal convention (green down),
/// while the shader expects glTF/WebGPU normals (green up).
fn flip_normal_green(image: &mut TextureImage) {
    for pixel in image.pixels.chunks_exact_mut(4) {
        pixel[1] = 255 - pixel[1];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a545_obj_uvs_are_flipped_for_wgpu_sampling() {
        let first_v = OBJ
            .lines()
            .find_map(|line| line.strip_prefix("vt "))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap();
        let model = a545().unwrap();
        assert!((model.vertices[0].uv[1] - (1.0 - first_v)).abs() < 1e-5);
    }

    #[test]
    fn a545_normal_map_is_converted_to_opengl_convention() {
        let raw = decode_png(NORMAL).unwrap();
        let model = a545().unwrap();
        assert_eq!(raw.pixels.len(), model.normal.pixels.len());
        assert_eq!(raw.pixels[1], 255 - model.normal.pixels[1]);
        assert_eq!(raw.pixels[0], model.normal.pixels[0]);
        assert_eq!(raw.pixels[2], model.normal.pixels[2]);
    }

    #[test]
    fn a545_obj_loads_the_model_and_all_three_maps() {
        let model = a545().unwrap();
        assert!(model.vertices.len() > 20_000);
        assert!(model.indices.len() > 60_000);
        for map in [&model.diffuse, &model.normal, &model.specular] {
            assert_eq!(map.width, 2048);
            assert_eq!(map.height, 2048);
            assert_eq!(map.pixels.len(), 2048 * 2048 * 4);
        }
        assert!(model.vertices.iter().all(|vertex| {
            vertex
                .position
                .iter()
                .chain(&vertex.normal)
                .all(|v| v.is_finite())
                && vertex.uv.iter().all(|v| v.is_finite())
        }));
        assert_eq!(
            std::mem::size_of::<WeaponVertex>(),
            32,
            "the vertex layout must match the GPU pipeline"
        );
    }
}
