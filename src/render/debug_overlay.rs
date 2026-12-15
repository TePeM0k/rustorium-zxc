use std::{collections::HashMap, slice};

use anyhow::{Result, anyhow};
use fontdue::{
    Font, FontSettings,
    layout::{CoordinateSystem, GlyphRasterConfig, Layout, LayoutSettings, TextStyle},
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct PanelLayout {
    font_px: u32,
    padding: u32,
    max_width: u32,
    max_height: u32,
}

struct Panel {
    texture: wgpu::Texture,
    binding: wgpu::BindGroup,
}

impl Panel {
    fn new(device: &wgpu::Device, pipeline: &wgpu::RenderPipeline, size: wgpu::Extent3d) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Debug text mask"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Debug text binding"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        Self { texture, binding }
    }
}

pub(super) struct DebugOverlay {
    pipeline: wgpu::RenderPipeline,
    font: Font,
    layout: Layout,
    glyphs: HashMap<GlyphRasterConfig, Vec<u8>>,
    mask: Vec<u8>,
    panel: Option<Panel>,
    last_layout: Option<PanelLayout>,
    last_text: String,
}

impl DebugOverlay {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Result<Self> {
        let font = Font::from_bytes(
            include_bytes!("../../assets/fonts/SpaceMono-Regular.ttf").as_slice(),
            FontSettings::default(),
        )
        .map_err(|error| anyhow!("load debug panel font: {error}"))?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Debug panel shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("debug_overlay.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Debug panel pipeline"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("panel_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("panel_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        Ok(Self {
            pipeline,
            font,
            layout: Layout::new(CoordinateSystem::PositiveYDown),
            glyphs: HashMap::new(),
            mask: Vec::new(),
            panel: None,
            last_layout: None,
            last_text: String::new(),
        })
    }

    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        viewport: &wgpu::SurfaceConfiguration,
        scale_factor: f64,
        text: &str,
    ) -> bool {
        let font_px = (15.0 * scale_factor).round().clamp(12.0, 48.0) as u32;
        let padding = (font_px * 2).div_ceil(3);
        let texture_limit = device.limits().max_texture_dimension_2d;
        let panel_layout = PanelLayout {
            font_px,
            padding,
            max_width: viewport
                .width
                .saturating_sub(padding * 2)
                .min(texture_limit),
            max_height: viewport
                .height
                .saturating_sub(padding * 2)
                .min(texture_limit),
        };
        if panel_layout.max_width <= padding * 2 || panel_layout.max_height <= padding * 2 {
            return false;
        }
        if self.last_layout == Some(panel_layout) && self.last_text == text {
            return true;
        }
        if self
            .last_layout
            .is_some_and(|layout| layout.font_px != font_px)
        {
            self.glyphs.clear();
        }

        self.layout.reset(&LayoutSettings {
            x: padding as f32,
            y: padding as f32,
            max_width: Some((panel_layout.max_width - padding * 2) as f32),
            ..Default::default()
        });
        self.layout.append(
            slice::from_ref(&self.font),
            &TextStyle::new(text, font_px as f32, 0),
        );
        let glyphs = self.layout.glyphs();
        let width = glyphs
            .iter()
            .map(|glyph| glyph.x as u32 + glyph.width as u32)
            .max()
            .unwrap_or(padding);
        let size = wgpu::Extent3d {
            width: (width + padding).min(panel_layout.max_width),
            height: (self.layout.height().ceil() as u32 + padding * 2).min(panel_layout.max_height),
            depth_or_array_layers: 1,
        };

        self.mask
            .resize(size.width as usize * size.height as usize, 0);
        self.mask.fill(0);
        let stride = size.width as usize;
        for glyph in glyphs
            .iter()
            .filter(|glyph| glyph.width != 0 && glyph.height != 0)
        {
            let bitmap = self
                .glyphs
                .entry(glyph.key)
                .or_insert_with(|| self.font.rasterize_config(glyph.key).1);
            for (row, bitmap_row) in bitmap.chunks_exact(glyph.width).enumerate() {
                let y = glyph.y as i32 + row as i32;
                if !(0..size.height as i32).contains(&y) {
                    continue;
                }
                let start = y as usize * stride;
                let mask_row = &mut self.mask[start..start + stride];
                for (column, &alpha) in bitmap_row.iter().enumerate() {
                    let x = glyph.x as i32 + column as i32;
                    if let Some(pixel) = mask_row.get_mut(x as usize) {
                        *pixel = (*pixel).max(alpha);
                    }
                }
            }
        }

        if self
            .panel
            .as_ref()
            .is_none_or(|panel| panel.texture.size() != size)
        {
            self.panel = Some(Panel::new(device, &self.pipeline, size));
        }
        let panel = self.panel.as_ref().unwrap();
        queue.write_texture(
            panel.texture.as_image_copy(),
            &self.mask,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width),
                rows_per_image: None,
            },
            size,
        );
        self.last_layout = Some(panel_layout);
        self.last_text.clear();
        self.last_text.push_str(text);
        true
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let (Some(panel), Some(layout)) = (&self.panel, self.last_layout) else {
            return;
        };
        let size = panel.texture.size();
        let margin = layout.padding as f32;
        pass.set_viewport(
            margin,
            margin,
            size.width as f32,
            size.height as f32,
            0.0,
            1.0,
        );
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &panel.binding, &[]);
        pass.draw(0..3, 0..1);
    }
}
