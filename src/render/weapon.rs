use bytemuck::cast_slice;

use super::MeshBuffers;
use crate::weapon::{TextureImage, WeaponModel, WeaponVertex};

pub const ATTRIBUTES: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];

pub struct Weapon {
    pub mesh: MeshBuffers,
    pub binding: wgpu::BindGroup,
}

pub fn texture_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("A-545 texture layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    })
}

impl Weapon {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        model: WeaponModel,
        layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let mesh = MeshBuffers::new(
            device,
            "A-545 mesh",
            cast_slice(&model.vertices),
            &model.indices,
        );
        let diffuse = upload_texture(
            device,
            queue,
            "A-545 diffuse",
            &model.diffuse,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        );
        let normal = upload_texture(
            device,
            queue,
            "A-545 normal",
            &model.normal,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let specular = upload_texture(
            device,
            queue,
            "A-545 specular",
            &model.specular,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("A-545 sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("A-545 textures"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        &diffuse.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(
                        &normal.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(
                        &specular.create_view(&Default::default()),
                    ),
                },
            ],
        });
        Self { mesh, binding }
    }
}

fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    image: &TextureImage,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    let mip_level_count = u32::BITS - image.width.max(image.height).leading_zeros();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    let mut width = image.width;
    let mut height = image.height;
    let mut pixels = image.pixels.clone();
    for level in 0..mip_level_count {
        let row_bytes = width as usize * 4;
        let padded_row = row_bytes.div_ceil(256) * 256;
        let mut rows = Vec::with_capacity(padded_row * height as usize);
        for row in pixels.chunks_exact(row_bytes) {
            rows.extend_from_slice(row);
            rows.resize(rows.len() + padded_row - row_bytes, 0);
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rows,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row as u32),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        if level + 1 == mip_level_count {
            break;
        }
        let next_width = (width / 2).max(1);
        let next_height = (height / 2).max(1);
        pixels = downsample(&pixels, width, height, next_width, next_height);
        width = next_width;
        height = next_height;
    }
    texture
}

fn downsample(
    pixels: &[u8],
    width: u32,
    height: u32,
    next_width: u32,
    next_height: u32,
) -> Vec<u8> {
    let mut output = vec![0; next_width as usize * next_height as usize * 4];
    for y in 0..next_height as usize {
        for x in 0..next_width as usize {
            let mut sum = [0u32; 4];
            let mut count = 0;
            for dy in 0..2 {
                for dx in 0..2 {
                    let sx = x * 2 + dx;
                    let sy = y * 2 + dy;
                    if sx >= width as usize || sy >= height as usize {
                        continue;
                    }
                    let offset = (sy * width as usize + sx) * 4;
                    for channel in 0..4 {
                        sum[channel] += u32::from(pixels[offset + channel]);
                    }
                    count += 1;
                }
            }
            let offset = (y * next_width as usize + x) * 4;
            for channel in 0..4 {
                output[offset + channel] = (sum[channel] / count) as u8;
            }
        }
    }
    output
}

const _: () = assert!(std::mem::size_of::<WeaponVertex>() == 32);
