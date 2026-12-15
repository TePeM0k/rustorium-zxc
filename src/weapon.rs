//! A-545 weapon asset: a minimal glTF binary reader for the extracted game model.
//!
//! The source GLB stores the weapon as several skinned meshes in their bind pose.
//! The weapon is rigid in the player's hands, so the skin is intentionally ignored:
//! vertices and indices are merged into one static mesh, while the two embedded
//! PNG images become the diffuse and normal maps.

use std::io::Cursor;

use anyhow::{Context, Result, bail, ensure};
use bytemuck::{Pod, Zeroable};
use serde::Deserialize;

pub const GLB: &[u8] = include_bytes!("../assets/weapons/a545.glb");

const GLB_MAGIC: u32 = 0x4654_6C67;
const CHUNK_JSON: u32 = 0x4E4F_534A;
const CHUNK_BIN: u32 = 0x004E_4942;
const COMPONENT_FLOAT: u32 = 5126;
const COMPONENT_U8: u32 = 5121;
const COMPONENT_U16: u32 = 5123;
const COMPONENT_U32: u32 = 5125;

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
    pub normal: TextureImage,
}

/// Meshes from the source asset that would fight with the parts we keep.
/// `folded_sight` duplicates the deployed rear sight at identical coordinates and
/// `fp_stencil` is a four-vertex helper quad from the original first-person rig.
const HIDDEN_PARTS: [&str; 3] = ["folded_sight", "fp_stencil", "bullets"];

pub fn a545() -> Result<WeaponModel> {
    WeaponModel::from_glb(GLB)
}

impl WeaponModel {
    fn from_glb(bytes: &[u8]) -> Result<Self> {
        let (gltf, bin) = split_glb(bytes)?;
        let mut vertices = Vec::new();
        let mut indices = Vec::new();

        for mesh in &gltf.meshes {
            if HIDDEN_PARTS.contains(&mesh.name.as_str()) {
                continue;
            }
            for primitive in &mesh.primitives {
                ensure!(
                    primitive.mode == 4,
                    "weapon primitive mode {} is not triangles",
                    primitive.mode
                );
                let positions = read_f32(&gltf, bin, primitive.attributes.position, 3)
                    .context("read weapon positions")?;
                let normals = read_f32(&gltf, bin, primitive.attributes.normal, 3)
                    .context("read weapon normals")?;
                let uvs = read_f32(&gltf, bin, primitive.attributes.uv, 2)
                    .context("read weapon texture coordinates")?;
                let count = positions.len() / 3;
                ensure!(
                    normals.len() / 3 == count && uvs.len() / 2 == count,
                    "weapon attribute counts do not match"
                );
                let base = vertices.len() as u32;
                for index in 0..count {
                    vertices.push(WeaponVertex {
                        position: [
                            positions[index * 3],
                            positions[index * 3 + 1],
                            positions[index * 3 + 2],
                        ],
                        normal: [
                            normals[index * 3],
                            normals[index * 3 + 1],
                            normals[index * 3 + 2],
                        ],
                        uv: [uvs[index * 2], uvs[index * 2 + 1]],
                    });
                }
                for index in read_indices(&gltf, bin, primitive.indices)
                    .context("read weapon indices")?
                {
                    ensure!(
                        u64::from(index) < u64::from(count as u32),
                        "weapon index is outside the vertex buffer"
                    );
                    indices.push(base + index);
                }
            }
        }
        ensure!(!vertices.is_empty() && !indices.is_empty(), "weapon is empty");

        let diffuse = image_bytes(&gltf, bin, "diffuse", 0)?;
        let normal = image_bytes(&gltf, bin, "normal", 1)?;
        Ok(Self {
            vertices,
            indices,
            diffuse: decode_png(diffuse).context("decode weapon diffuse map")?,
            normal: decode_png(normal).context("decode weapon normal map")?,
        })
    }
}

fn split_glb(bytes: &[u8]) -> Result<(Gltf, &[u8])> {
    ensure!(bytes.len() >= 12, "weapon GLB is too short");
    let magic = u32::from_le_bytes(bytes[0..4].try_into()?);
    let version = u32::from_le_bytes(bytes[4..8].try_into()?);
    let total = u32::from_le_bytes(bytes[8..12].try_into()?) as usize;
    ensure!(magic == GLB_MAGIC, "weapon asset is not a GLB");
    ensure!(version == 2, "unsupported weapon GLB version {version}");
    ensure!(
        total == bytes.len(),
        "weapon GLB length does not match its header"
    );

    let mut offset = 12;
    let mut json = None;
    let mut bin = None;
    while offset < total {
        ensure!(
            offset + 8 <= total,
            "weapon GLB chunk header is out of bounds"
        );
        let length = u32::from_le_bytes(bytes[offset..offset + 4].try_into()?) as usize;
        let kind = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into()?);
        let start = offset + 8;
        let end = start
            .checked_add(length)
            .filter(|&end| end <= total)
            .context("weapon GLB chunk is out of bounds")?;
        match kind {
            CHUNK_JSON => json = Some(bytes[start..end].trim_ascii()),
            CHUNK_BIN => bin = Some(&bytes[start..end]),
            _ => {}
        }
        offset = end;
    }
    let json = json.context("weapon GLB has no JSON chunk")?;
    let gltf = serde_json::from_slice(json).context("parse weapon GLB JSON")?;
    Ok((gltf, bin.context("weapon GLB has no binary chunk")?))
}

fn read_f32(gltf: &Gltf, bin: &[u8], accessor: u32, components: usize) -> Result<Vec<f32>> {
    let accessor = gltf
        .accessors
        .get(accessor as usize)
        .context("missing weapon accessor")?;
    ensure!(
        accessor.component_type == COMPONENT_FLOAT,
        "weapon attribute is not a float"
    );
    let (data, stride) = accessor_bytes(gltf, bin, accessor, components * 4)?;
    let mut values = Vec::with_capacity(accessor.count as usize * components);
    for index in 0..accessor.count as usize {
        let start = index * stride;
        for component in 0..components {
            let offset = start + component * 4;
            values.push(f32::from_le_bytes(
                data[offset..offset + 4]
                    .try_into()
                    .context("truncated weapon attribute")?,
            ));
        }
    }
    Ok(values)
}

fn read_indices(gltf: &Gltf, bin: &[u8], accessor: u32) -> Result<Vec<u32>> {
    let accessor = gltf
        .accessors
        .get(accessor as usize)
        .context("missing weapon index accessor")?;
    let size = match accessor.component_type {
        COMPONENT_U8 => 1,
        COMPONENT_U16 => 2,
        COMPONENT_U32 => 4,
        other => bail!("unsupported weapon index component type {other}"),
    };
    let (data, stride) = accessor_bytes(gltf, bin, accessor, size)?;
    let mut values = Vec::with_capacity(accessor.count as usize);
    for index in 0..accessor.count as usize {
        let start = index * stride;
        let value = match size {
            1 => u32::from(data[start]),
            2 => u32::from(u16::from_le_bytes(
                data[start..start + 2]
                    .try_into()
                    .context("truncated weapon index")?,
            )),
            _ => u32::from_le_bytes(
                data[start..start + 4]
                    .try_into()
                    .context("truncated weapon index")?,
            ),
        };
        values.push(value);
    }
    Ok(values)
}

fn accessor_bytes<'a>(
    gltf: &Gltf,
    bin: &'a [u8],
    accessor: &Accessor,
    element_size: usize,
) -> Result<(&'a [u8], usize)> {
    let view = accessor
        .buffer_view
        .and_then(|index| gltf.buffer_views.get(index as usize))
        .context("missing weapon buffer view")?;
    ensure!(view.buffer == 0, "weapon uses an unexpected buffer");
    let stride = view.byte_stride.unwrap_or(element_size as u32) as usize;
    ensure!(stride >= element_size, "weapon buffer stride is too small");
    let start = view.byte_offset.unwrap_or(0) as usize + accessor.byte_offset.unwrap_or(0) as usize;
    let length = view.byte_length as usize;
    ensure!(
        start + length <= bin.len(),
        "weapon buffer view is outside the binary chunk"
    );
    let needed = if accessor.count == 0 {
        0
    } else {
        (accessor.count as usize - 1) * stride + element_size
    };
    ensure!(needed <= length, "weapon accessor is too large for its view");
    Ok((&bin[start..start + length], stride))
}

fn image_bytes<'a>(gltf: &Gltf, bin: &'a [u8], name: &str, fallback: usize) -> Result<&'a [u8]> {
    let index = gltf
        .images
        .iter()
        .position(|image| image.name.as_deref() == Some(name))
        .unwrap_or(fallback);
    let view = gltf
        .images
        .get(index)
        .and_then(|image| image.buffer_view)
        .and_then(|index| gltf.buffer_views.get(index as usize))
        .with_context(|| format!("missing weapon {name} image"))?;
    ensure!(view.buffer == 0, "weapon image uses an unexpected buffer");
    let start = view.byte_offset.unwrap_or(0) as usize;
    let end = start + view.byte_length as usize;
    ensure!(
        end <= bin.len(),
        "weapon image is outside the binary chunk"
    );
    Ok(&bin[start..end])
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

#[derive(Deserialize)]
struct Gltf {
    #[serde(default)]
    meshes: Vec<Mesh>,
    accessors: Vec<Accessor>,
    #[serde(rename = "bufferViews")]
    buffer_views: Vec<BufferView>,
    #[serde(default)]
    images: Vec<Image>,
}

#[derive(Deserialize)]
struct Mesh {
    #[serde(default)]
    name: String,
    primitives: Vec<Primitive>,
}

#[derive(Deserialize)]
struct Primitive {
    attributes: Attributes,
    indices: u32,
    #[serde(default = "triangle_mode")]
    mode: u32,
}

fn triangle_mode() -> u32 {
    4
}

#[derive(Deserialize)]
struct Attributes {
    #[serde(rename = "POSITION")]
    position: u32,
    #[serde(rename = "NORMAL")]
    normal: u32,
    #[serde(rename = "TEXCOORD_0")]
    uv: u32,
}

#[derive(Deserialize)]
struct Accessor {
    #[serde(rename = "bufferView")]
    buffer_view: Option<u32>,
    #[serde(default, rename = "byteOffset")]
    byte_offset: Option<u32>,
    #[serde(rename = "componentType")]
    component_type: u32,
    count: u32,
}

#[derive(Deserialize)]
struct BufferView {
    buffer: u32,
    #[serde(default, rename = "byteOffset")]
    byte_offset: Option<u32>,
    #[serde(rename = "byteLength")]
    byte_length: u32,
    #[serde(default, rename = "byteStride")]
    byte_stride: Option<u32>,
}

#[derive(Deserialize)]
struct Image {
    name: Option<String>,
    #[serde(rename = "bufferView")]
    buffer_view: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a545_glb_merges_the_weapon_meshes_and_its_textures() {
        let model = a545().unwrap();
        assert!(model.vertices.len() > 20_000);
        assert!(model.indices.len() > 60_000);
        assert_eq!(model.diffuse.width, 2048);
        assert_eq!(model.diffuse.height, 2048);
        assert_eq!(model.normal.width, 2048);
        assert_eq!(model.normal.height, 2048);
        assert!(model.vertices.iter().all(|vertex| {
            vertex.position.iter().chain(&vertex.normal).all(|v| v.is_finite())
                && vertex.uv.iter().all(|v| v.is_finite())
        }));
        assert_eq!(
            std::mem::size_of::<WeaponVertex>(),
            32,
            "the vertex layout must match the GPU pipeline"
        );
    }
}
