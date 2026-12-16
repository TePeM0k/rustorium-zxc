mod character;
mod debug_overlay;
mod hud_atlas;
mod hud_overlay;
mod ui_anim;
mod weapon;

use std::{io::Cursor, str::FromStr, sync::Arc, time::Instant};

use anyhow::{Context, Result, bail, ensure};
use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3, vec3};
use wgpu::util::DeviceExt;
use winit::{dpi::PhysicalSize, window::Window};

use crate::{
    appearance::Appearance,
    character::{HandPose, JointTransforms, Pose},
    effects::{EffectVertex, MAX_EFFECT_VERTICES},
    feedback::ScreenEffects,
    hud::{Hud, HudLayout, Rect, Screen},
    inventory::Items,
    item::Item,
    player::PlayerView,
    scene::WORLD_SIZE,
    settings::Settings,
    voxel::{Mesh, Vertex},
};

use self::character::{CharacterMesh, CharacterVertex};
use self::debug_overlay::DebugOverlay;
use self::hud_overlay::HudOverlay;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Vulkan,
    OpenGl,
}

impl Backend {
    pub fn name(self) -> &'static str {
        match self {
            Self::Vulkan => "Vulkan",
            Self::OpenGl => "OpenGL",
        }
    }

    fn api(self) -> wgpu::Backend {
        match self {
            Self::Vulkan => wgpu::Backend::Vulkan,
            Self::OpenGl => wgpu::Backend::Gl,
        }
    }
}

impl FromStr for Backend {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        match value.to_ascii_lowercase().as_str() {
            "vulkan" => Ok(Self::Vulkan),
            "opengl" => Ok(Self::OpenGl),
            _ => bail!("unknown renderer {value:?}; use vulkan or opengl"),
        }
    }
}

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24Plus;
const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32, 4 => Uint32
];
const BLOCK_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<Vertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &VERTEX_ATTRIBUTES,
};
const EFFECT_ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x4, 2 => Float32x2, 3 => Float32
];
const EFFECT_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<EffectVertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &EFFECT_ATTRIBUTES,
};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewUniform {
    view_projection: [[f32; 4]; 4],
    eye: [f32; 4],
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    viewport: [f32; 4],
    effects: [f32; 4],
    highlight: [f32; 4],
    held_transform: [[f32; 4]; 4],
    weapon_transform: [[f32; 4]; 4],
    time: [f32; 4],
    cloud: [f32; 4],
    sun_view_projection: [[f32; 4]; 4],
    shadow: [f32; 4],
}

impl ViewUniform {
    fn new(frame: &Frame<'_>, config: &wgpu::SurfaceConfiguration, time: f32) -> Self {
        let camera = frame.player.camera;
        let (width, height) = (config.width as f32, config.height as f32);
        let aspect = width / height;
        let scale = (frame.player.fov_y * 0.5).tan();
        let (forward, right, up) = camera.basis();
        let cloud_quality = if frame.settings.clouds {
            frame.settings.cloud_quality()
        } else {
            -1.0
        };
        let shadow_quality = frame.settings.shadow_quality();
        let player_shadows =
            frame.hud.screen.in_game() && frame.settings.player_shadows && shadow_quality > 0;
        let (sun_view_projection, shadow_range) = sun_view_projection(WORLD_SIZE.as_vec3());
        Self {
            view_projection: camera
                .view_projection_fov(aspect, frame.player.fov_y)
                .to_cols_array_2d(),
            eye: camera.eye.extend(1.0).to_array(),
            forward: forward.extend(0.0).to_array(),
            right: (right * scale * aspect).extend(0.0).to_array(),
            up: (up * scale).extend(0.0).to_array(),
            viewport: [width, height, u8::from(config.format.is_srgb()) as f32, 0.0],
            effects: [frame.effects.hurt, frame.effects.death, 1.0, 0.0],
            highlight: frame
                .highlight
                .map_or([0.0; 4], |cell| cell.as_vec3().extend(1.0).to_array()),
            held_transform: frame.player.held_transform.to_cols_array_2d(),
            weapon_transform: frame.player.weapon_transform.to_cols_array_2d(),
            time: [time, 0.0, 0.0, 0.0],
            cloud: [
                time,
                frame.settings.cloud_distance(),
                frame.settings.cloud_amount(),
                cloud_quality,
            ],
            sun_view_projection: sun_view_projection.to_cols_array_2d(),
            shadow: [
                f32::from(shadow_quality),
                shadow_resolution(shadow_quality) as f32,
                shadow_range,
                if player_shadows { 1.0 } else { 0.0 },
            ],
        }
    }

    fn preview(viewport: Rect, srgb: bool, alpha: f32) -> Self {
        let eye = vec3(0.0, 1.28, -3.2);
        let center = vec3(0.0, 0.91, 0.0);
        let half_height = 1.08;
        let half_width = half_height * viewport.size.x / viewport.size.y;
        let projection = Mat4::orthographic_rh(
            -half_width,
            half_width,
            -half_height,
            half_height,
            0.1,
            12.0,
        );
        let view = Mat4::look_at_rh(eye, center, Vec3::Y);
        Self {
            view_projection: (projection * view).to_cols_array_2d(),
            eye: eye.extend(1.0).to_array(),
            forward: [0.0; 4],
            right: [0.0; 4],
            up: [0.0; 4],
            viewport: [viewport.size.x, viewport.size.y, u8::from(srgb) as f32, 0.0],
            effects: [0.0, 0.0, alpha, 0.0],
            highlight: [0.0; 4],
            held_transform: Mat4::IDENTITY.to_cols_array_2d(),
            weapon_transform: Mat4::IDENTITY.to_cols_array_2d(),
            time: [0.0; 4],
            cloud: [0.0; 4],
            sun_view_projection: Mat4::IDENTITY.to_cols_array_2d(),
            shadow: [0.0; 4],
        }
    }
}

fn sun_direction() -> Vec3 {
    vec3(-0.420, 0.320, -0.849).normalize()
}

fn shadow_resolution(quality: u16) -> u32 {
    match quality {
        0 => 1,
        1 => 1024,
        2 => 2048,
        _ => 4096,
    }
}

/// Fits an orthographic sun camera tightly around the whole voxel world.
fn sun_view_projection(size: Vec3) -> (Mat4, f32) {
    let sun = sun_direction();
    let center = size * 0.5;
    let view = Mat4::look_at_rh(center + sun * 160.0, center, Vec3::Y);
    let corners = [
        vec3(0.0, 0.0, 0.0),
        vec3(size.x, 0.0, 0.0),
        vec3(0.0, size.y, 0.0),
        vec3(size.x, size.y, 0.0),
        vec3(0.0, 0.0, size.z),
        vec3(size.x, 0.0, size.z),
        vec3(0.0, size.y, size.z),
        vec3(size.x, size.y, size.z),
    ];
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for corner in corners {
        let point = view.transform_point3(corner);
        min = min.min(point);
        max = max.max(point);
    }
    let padding = 1.0;
    let near = (-max.z - padding).max(0.05);
    let far = -min.z + padding;
    let projection = Mat4::orthographic_rh(
        min.x - padding,
        max.x + padding,
        min.y - padding,
        max.y + padding,
        near,
        far,
    );
    (projection * view, far - near)
}

struct MeshBuffers {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
}

impl MeshBuffers {
    fn new(device: &wgpu::Device, label: &str, vertices: &[u8], indices: &[u32]) -> Self {
        Self {
            vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: vertices,
                usage: wgpu::BufferUsages::VERTEX,
            }),
            indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytemuck::cast_slice(indices),
                usage: wgpu::BufferUsages::INDEX,
            }),
            index_count: indices.len() as u32,
        }
    }

    fn voxels(device: &wgpu::Device, label: &str, mesh: &Mesh) -> Self {
        Self::new(
            device,
            label,
            bytemuck::cast_slice(&mesh.vertices),
            &mesh.indices,
        )
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, first_index: u32) {
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(first_index..self.index_count, 0, 0..1);
    }
}

struct Character {
    pipeline: wgpu::RenderPipeline,
    /// Same mesh and shader, but alpha blended so the preview can fade in.
    preview_pipeline: wgpu::RenderPipeline,
    mesh: MeshBuffers,
    hands_start: u32,
    pose: Uniform,
    appearance: Appearance,
}

impl Character {
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, pose: &Uniform, hands: bool) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(1, &pose.binding, &[]);
        self.mesh
            .draw(pass, if hands { self.hands_start } else { 0 });
    }

    fn draw_preview(&self, pass: &mut wgpu::RenderPass<'_>, pose: &Uniform) {
        pass.set_pipeline(&self.preview_pipeline);
        pass.set_bind_group(1, &pose.binding, &[]);
        self.mesh.draw(pass, 0);
    }
}

struct CharacterPreview {
    camera: Uniform,
    pose: Uniform,
    idle_joints: JointTransforms,
}

/// A remote player's avatar, posed on the CPU for this frame.
pub struct RemotePlayerView {
    pub appearance: Appearance,
    pub joints: JointTransforms,
    pub held: Option<Item>,
    pub held_transform: Mat4,
    pub weapon_transform: Mat4,
}

pub struct Frame<'a> {
    pub player: &'a PlayerView,
    pub hud: &'a Hud,
    pub items: &'a Items,
    pub settings: &'a Settings,
    pub remotes: &'a [RemotePlayerView],
    pub reticle: bool,
    pub highlight: Option<IVec3>,
    pub mining_progress: f32,
    pub debug_text: Option<&'a str>,
    pub effects: ScreenEffects,
    pub now: Instant,
}

pub struct Renderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter_info: wgpu::AdapterInfo,
    config: wgpu::SurfaceConfiguration,
    depth: wgpu::TextureView,
    shadow_layout: wgpu::BindGroupLayout,
    shadow_pipeline: wgpu::RenderPipeline,
    character_shadow_pipeline: wgpu::RenderPipeline,
    shadow_map: wgpu::TextureView,
    player_shadow_map: wgpu::TextureView,
    shadow_binding: wgpu::BindGroup,
    shadow_size: u32,
    shadow_valid: bool,
    menu_background: wgpu::RenderPipeline,
    menu_background_texture: wgpu::BindGroup,
    cloud_noise: wgpu::BindGroup,
    sky: wgpu::RenderPipeline,
    world: wgpu::RenderPipeline,
    drop: wgpu::RenderPipeline,
    held: wgpu::RenderPipeline,
    held_meshes: [Option<MeshBuffers>; Item::ALL.len()],
    weapon_pipeline: wgpu::RenderPipeline,
    weapon_drop_pipeline: wgpu::RenderPipeline,
    effects_pipeline: wgpu::RenderPipeline,
    effects_buffer: wgpu::Buffer,
    effects_count: u32,
    weapon: weapon::Weapon,
    character: Character,
    reticle: wgpu::RenderPipeline,
    feedback: wgpu::RenderPipeline,
    debug_overlay: DebugOverlay,
    hud_overlay: HudOverlay,
    camera: Uniform,
    shadow_pose: Uniform,
    preview: CharacterPreview,
    character_layout: wgpu::BindGroupLayout,
    transform_layout: wgpu::BindGroupLayout,
    remote_poses: Vec<Uniform>,
    remote_item_poses: Vec<Uniform>,
    remote_weapon_poses: Vec<Uniform>,
    remote_meshes: Vec<(Appearance, MeshBuffers)>,
    remote_draw: Vec<usize>,
    remote_held: Vec<Option<Item>>,
    remote_item_pipeline: wgpu::RenderPipeline,
    remote_weapon_pipeline: wgpu::RenderPipeline,
    mesh: Option<MeshBuffers>,
    drop_mesh: Option<MeshBuffers>,
    weapon_drop_mesh: Option<MeshBuffers>,
    drawable: bool,
    started: Instant,
}

impl Renderer {
    pub async fn new(window: Arc<Window>, backend: Backend, mesh: &Mesh) -> Result<Self> {
        let api = backend.api();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::from(api),
            ..Default::default()
        });
        let size = window.inner_size();
        let surface = instance
            .create_surface(window)
            .context("create window surface")?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .context("no compatible graphics adapter")?;
        let info = adapter.get_info();
        anyhow::ensure!(
            info.backend == api,
            "unexpected graphics backend {:?}",
            info.backend
        );

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Rustorium device"),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                    .using_resolution(adapter.limits()),
                ..Default::default()
            })
            .await
            .context("create graphics device")?;

        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .context("graphics adapter cannot present to this window")?;
        if let Some(format) = surface
            .get_capabilities(&adapter)
            .formats
            .into_iter()
            .find(wgpu::TextureFormat::is_srgb)
        {
            config.format = format;
        }
        config.present_mode = wgpu::PresentMode::Fifo;

        device.push_error_scope(wgpu::ErrorFilter::Validation);
        surface.configure(&device, &config);
        let depth = depth_view(&device, &config);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Rustorium shaders"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("frame.wgsl"),
                    include_str!("world.wgsl"),
                    include_str!("shadow.wgsl"),
                    include_str!("character.wgsl"),
                    include_str!("weapon.wgsl"),
                    include_str!("effects.wgsl")
                )
                .into(),
            ),
        });
        let bind_layout = uniform_layout(
            &device,
            "Camera",
            size_of::<ViewUniform>(),
            wgpu::ShaderStages::VERTEX_FRAGMENT,
        );
        let character_layout = uniform_layout(
            &device,
            "Character joints",
            size_of::<JointTransforms>(),
            wgpu::ShaderStages::VERTEX,
        );
        let transform_layout = uniform_layout(
            &device,
            "Remote item transform",
            size_of::<[[f32; 4]; 4]>(),
            wgpu::ShaderStages::VERTEX,
        );
        let weapon_texture_layout = weapon::texture_layout(&device);
        let camera = Uniform::new(&device, "Camera", &bind_layout, size_of::<ViewUniform>());
        let pose = Uniform::new(
            &device,
            "Character joints",
            &character_layout,
            size_of::<JointTransforms>(),
        );
        let shadow_pose = Uniform::new(
            &device,
            "Shadow character joints",
            &character_layout,
            size_of::<JointTransforms>(),
        );
        let preview = CharacterPreview {
            camera: Uniform::new(
                &device,
                "Inventory camera",
                &bind_layout,
                size_of::<ViewUniform>(),
            ),
            pose: Uniform::new(
                &device,
                "Inventory character joints",
                &character_layout,
                size_of::<JointTransforms>(),
            ),
            idle_joints: Pose::default().body(Vec3::ZERO, 0.0, 0.0, HandPose::default()),
        };
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Scene pipeline layout"),
            bind_group_layouts: &[&bind_layout],
            push_constant_ranges: &[],
        });
        let shadow_layout = create_shadow_layout(&device);
        let world_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("World pipeline layout"),
                bind_group_layouts: &[&bind_layout, &shadow_layout],
                push_constant_ranges: &[],
            });
        let (menu_texture_layout, menu_background_texture) =
            load_menu_background(&device, &queue, config.format.is_srgb())?;
        let menu_background_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Menu background pipeline layout"),
                bind_group_layouts: &[&bind_layout, &menu_texture_layout],
                push_constant_ranges: &[],
            });
        let (cloud_noise_layout, cloud_noise) = load_cloud_noise(&device, &queue)?;
        let sky_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Sky pipeline layout"),
            bind_group_layouts: &[&bind_layout, &cloud_noise_layout],
            push_constant_ranges: &[],
        });
        let character_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Character pipeline layout"),
                bind_group_layouts: &[&bind_layout, &character_layout],
                push_constant_ranges: &[],
            });
        let weapon_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("A-545 pipeline layout"),
                bind_group_layouts: &[&bind_layout, &weapon_texture_layout],
                push_constant_ranges: &[],
            });
        let remote_item_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Remote item pipeline layout"),
            bind_group_layouts: &[&bind_layout, &shadow_layout, &transform_layout],
            push_constant_ranges: &[],
        });
        let remote_weapon_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Remote A-545 pipeline layout"),
            bind_group_layouts: &[&bind_layout, &weapon_texture_layout, &transform_layout],
            push_constant_ranges: &[],
        });
        let make_pipeline = |label,
                             layout: &wgpu::PipelineLayout,
                             vertex,
                             fragment,
                             buffers: &[wgpu::VertexBufferLayout<'_>],
                             depth_write: Option<bool>| {
            let targets = [Some(wgpu::ColorTargetState {
                format: config.format,
                blend: depth_write
                    .is_none()
                    .then_some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &targets,
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: (depth_write == Some(true)).then_some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: depth_write.map(|write| wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: write,
                    depth_compare: if write {
                        wgpu::CompareFunction::Less
                    } else {
                        wgpu::CompareFunction::Always
                    },
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        };
        let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Sun shadow map"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("shadow_vs"),
                compilation_options: Default::default(),
                buffers: &[BLOCK_LAYOUT],
            },
            fragment: None,
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: SHADOW_FORMAT,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 2.0,
                    clamp: 0.0,
                },
            }),
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let character_shadow_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Player shadow map"),
                layout: Some(&character_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("character_shadow_vs"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: size_of::<CharacterVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &character::ATTRIBUTES,
                    }],
                },
                fragment: None,
                primitive: wgpu::PrimitiveState {
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: SHADOW_FORMAT,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Less,
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState {
                        constant: 2,
                        slope_scale: 2.0,
                        clamp: 0.0,
                    },
                }),
                multisample: Default::default(),
                multiview: None,
                cache: None,
            });
        let menu_background = make_pipeline(
            "Menu background",
            &menu_background_layout,
            "fullscreen_vs",
            "menu_background_fs",
            &[],
            Some(false),
        );
        let sky = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Sky"),
            layout: Some(&sky_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("sky_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("sky_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let world = make_pipeline(
            "Voxels",
            &world_pipeline_layout,
            "world_vs",
            "world_fs",
            &[BLOCK_LAYOUT],
            Some(true),
        );
        let drop = make_pipeline(
            "Dropped item",
            &world_pipeline_layout,
            "world_vs",
            "held_fs",
            &[BLOCK_LAYOUT],
            Some(true),
        );
        let held = make_pipeline(
            "Held block",
            &world_pipeline_layout,
            "held_vs",
            "held_fs",
            &[BLOCK_LAYOUT],
            Some(true),
        );
        let held_meshes = Item::ALL.map(|item| {
            (!item.is_rifle()).then(|| MeshBuffers::voxels(&device, "Held item mesh", &item.mesh()))
        });
        let weapon_pipeline = make_pipeline(
            "A-545",
            &weapon_pipeline_layout,
            "weapon_vs",
            "weapon_fs",
            &[wgpu::VertexBufferLayout {
                array_stride: size_of::<crate::weapon::WeaponVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &weapon::ATTRIBUTES,
            }],
            Some(true),
        );
        let weapon_drop_pipeline = make_pipeline(
            "Dropped A-545",
            &weapon_pipeline_layout,
            "weapon_drop_vs",
            "weapon_fs",
            &[wgpu::VertexBufferLayout {
                array_stride: size_of::<crate::weapon::WeaponVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &weapon::ATTRIBUTES,
            }],
            Some(true),
        );
        let remote_item_pipeline = make_pipeline(
            "Remote held item",
            &remote_item_layout,
            "held_remote_vs",
            "held_fs",
            &[BLOCK_LAYOUT],
            Some(true),
        );
        let remote_weapon_pipeline = make_pipeline(
            "Remote A-545",
            &remote_weapon_layout,
            "weapon_remote_vs",
            "weapon_fs",
            &[wgpu::VertexBufferLayout {
                array_stride: size_of::<crate::weapon::WeaponVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &weapon::ATTRIBUTES,
            }],
            Some(true),
        );
        let effects_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Tracers and smoke"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("effect_vs"),
                compilation_options: Default::default(),
                buffers: &[EFFECT_LAYOUT],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("effect_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let effects_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Effect vertices"),
            size: (MAX_EFFECT_VERTICES * size_of::<EffectVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let weapon = weapon::Weapon::new(
            &device,
            &queue,
            crate::weapon::a545().context("load A-545 weapon")?,
            &weapon_texture_layout,
        );
        let reticle = make_pipeline(
            "Reticle",
            &pipeline_layout,
            "fullscreen_vs",
            "reticle_fs",
            &[],
            Some(false),
        );
        let feedback = make_pipeline(
            "Player feedback",
            &pipeline_layout,
            "fullscreen_vs",
            "feedback_fs",
            &[],
            None,
        );
        let debug_overlay = DebugOverlay::new(&device, config.format)?;
        let hud_overlay = HudOverlay::new(&device, &queue, config.format)?;
        let character_pipeline = make_pipeline(
            "Character",
            &character_pipeline_layout,
            "character_vs",
            "character_fs",
            &[wgpu::VertexBufferLayout {
                array_stride: size_of::<CharacterVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &character::ATTRIBUTES,
            }],
            Some(true),
        );
        let character_preview_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Character preview"),
                layout: Some(&character_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("character_vs"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: size_of::<CharacterVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &character::ATTRIBUTES,
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("character_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: config.format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Less,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview: None,
                cache: None,
            });
        let appearance = Appearance::default();
        let explorer = CharacterMesh::explorer(appearance);
        let character = Character {
            pipeline: character_pipeline,
            preview_pipeline: character_preview_pipeline,
            mesh: MeshBuffers::new(
                &device,
                "Character mesh",
                bytemuck::cast_slice(&explorer.vertices),
                &explorer.indices,
            ),
            hands_start: explorer.hands_start,
            pose,
            appearance,
        };
        let mesh =
            (!mesh.indices.is_empty()).then(|| MeshBuffers::voxels(&device, "Voxel mesh", mesh));
        let drop_mesh = None;
        let weapon_drop_mesh = None;
        let (shadow_map, player_shadow_map, shadow_binding) =
            create_shadow_target(&device, &shadow_layout, 1);
        if let Some(error) = device.pop_error_scope().await {
            bail!("graphics pipeline validation failed: {error}");
        }

        eprintln!("Rustorium renderer: {} ({})", backend.name(), info.name);
        Ok(Self {
            surface,
            device,
            queue,
            adapter_info: info,
            config,
            depth,
            shadow_layout,
            shadow_pipeline,
            character_shadow_pipeline,
            shadow_map,
            player_shadow_map,
            shadow_binding,
            shadow_size: 1,
            shadow_valid: false,
            menu_background,
            menu_background_texture,
            cloud_noise,
            sky,
            world,
            drop,
            held,
            held_meshes,
            weapon_pipeline,
            weapon_drop_pipeline,
            effects_pipeline,
            effects_buffer,
            effects_count: 0,
            weapon,
            character,
            reticle,
            feedback,
            debug_overlay,
            hud_overlay,
            camera,
            shadow_pose,
            preview,
            character_layout,
            transform_layout,
            remote_poses: Vec::new(),
            remote_item_poses: Vec::new(),
            remote_weapon_poses: Vec::new(),
            remote_meshes: Vec::new(),
            remote_draw: Vec::new(),
            remote_held: Vec::new(),
            remote_item_pipeline,
            remote_weapon_pipeline,
            mesh,
            drop_mesh,
            weapon_drop_mesh,
            drawable: size.width != 0 && size.height != 0,
            started: Instant::now(),
        })
    }

    fn prepare_remotes(&mut self, remotes: &[RemotePlayerView]) {
        self.remote_draw.clear();
        self.remote_held.clear();
        if self.remote_poses.len() < remotes.len() {
            self.remote_poses.resize_with(remotes.len(), || {
                Uniform::new(
                    &self.device,
                    "Remote character joints",
                    &self.character_layout,
                    size_of::<JointTransforms>(),
                )
            });
        }
        if self.remote_item_poses.len() < remotes.len() {
            self.remote_item_poses.resize_with(remotes.len(), || {
                Uniform::new(
                    &self.device,
                    "Remote held transform",
                    &self.transform_layout,
                    size_of::<[[f32; 4]; 4]>(),
                )
            });
            self.remote_weapon_poses.resize_with(remotes.len(), || {
                Uniform::new(
                    &self.device,
                    "Remote weapon transform",
                    &self.transform_layout,
                    size_of::<[[f32; 4]; 4]>(),
                )
            });
        }
        for (index, remote) in remotes.iter().enumerate() {
            self.remote_poses[index].write(
                &self.queue,
                &remote.joints.map(|joint| joint.to_cols_array_2d()),
            );
            self.remote_item_poses[index]
                .write(&self.queue, &remote.held_transform.to_cols_array_2d());
            self.remote_weapon_poses[index]
                .write(&self.queue, &remote.weapon_transform.to_cols_array_2d());
            let mesh_index = match self
                .remote_meshes
                .iter()
                .position(|(appearance, _)| *appearance == remote.appearance)
            {
                Some(index) => index,
                None => {
                    let mesh = CharacterMesh::explorer(remote.appearance);
                    let buffers = MeshBuffers::new(
                        &self.device,
                        "Remote character mesh",
                        bytemuck::cast_slice(&mesh.vertices),
                        &mesh.indices,
                    );
                    self.remote_meshes.push((remote.appearance, buffers));
                    self.remote_meshes.len() - 1
                }
            };
            self.remote_draw.push(mesh_index);
            self.remote_held.push(remote.held);
        }
        self.remote_poses.truncate(remotes.len());
        self.remote_item_poses.truncate(remotes.len());
        self.remote_weapon_poses.truncate(remotes.len());
    }

    fn draw_remote_players(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.remote_draw.is_empty() {
            return;
        }
        pass.set_pipeline(&self.character.pipeline);
        for (pose, &mesh_index) in self.remote_poses.iter().zip(&self.remote_draw) {
            pass.set_bind_group(1, &pose.binding, &[]);
            self.remote_meshes[mesh_index].1.draw(pass, 0);
        }
        for (index, held) in self.remote_held.iter().enumerate() {
            let Some(item) = held else {
                continue;
            };
            if item.is_rifle() {
                pass.set_pipeline(&self.remote_weapon_pipeline);
                pass.set_bind_group(1, &self.weapon.binding, &[]);
                pass.set_bind_group(2, &self.remote_weapon_poses[index].binding, &[]);
                self.weapon.mesh.draw(pass, 0);
            } else if let Some(mesh_index) = Item::ALL.iter().position(|&entry| entry == *item)
                && let Some(mesh) = &self.held_meshes[mesh_index]
            {
                pass.set_pipeline(&self.remote_item_pipeline);
                pass.set_bind_group(1, &self.shadow_binding, &[]);
                pass.set_bind_group(2, &self.remote_item_poses[index].binding, &[]);
                mesh.draw(pass, 0);
            }
        }
    }

    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            self.drawable = false;
            return;
        }
        if !self.drawable || size.width != self.config.width || size.height != self.config.height {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface.configure(&self.device, &self.config);
            self.depth = depth_view(&self.device, &self.config);
        }
        self.drawable = true;
    }

    pub fn aspect_ratio(&self) -> f32 {
        self.config.width as f32 / self.config.height as f32
    }

    pub fn set_vsync(&mut self, enabled: bool) {
        let present_mode = if enabled {
            wgpu::PresentMode::Fifo
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        if self.config.present_mode != present_mode {
            self.config.present_mode = present_mode;
            if self.drawable {
                self.surface.configure(&self.device, &self.config);
            }
        }
    }

    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.adapter_info
    }

    pub fn hud_layout(&self, scale_factor: f64, admin: bool) -> HudLayout {
        HudLayout::new(
            PhysicalSize::new(self.config.width, self.config.height),
            scale_factor,
            admin,
        )
    }

    /// Whether the menu overlay still has easing in flight and needs another frame.
    pub fn ui_animating(&self) -> bool {
        self.hud_overlay.ui_animating()
    }

    pub fn update_world(&mut self, mesh: &Mesh) {
        self.mesh = (!mesh.indices.is_empty())
            .then(|| MeshBuffers::voxels(&self.device, "Voxel mesh", mesh));
        self.shadow_valid = false;
    }

    fn render_shadow_map(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Sun shadow map"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_map,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.shadow_pipeline);
        pass.set_bind_group(0, &self.camera.binding, &[]);
        if let Some(mesh) = &self.mesh {
            mesh.draw(&mut pass, 0);
        }
    }

    fn render_player_shadow_map(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Player shadow map"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.player_shadow_map,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.character_shadow_pipeline);
        pass.set_bind_group(0, &self.camera.binding, &[]);
        pass.set_bind_group(1, &self.shadow_pose.binding, &[]);
        self.character.mesh.draw(&mut pass, 0);
        for (pose, &mesh_index) in self.remote_poses.iter().zip(&self.remote_draw) {
            pass.set_bind_group(1, &pose.binding, &[]);
            self.remote_meshes[mesh_index].1.draw(&mut pass, 0);
        }
    }

    pub fn update_drops(&mut self, mesh: &Mesh) {
        self.drop_mesh = (!mesh.indices.is_empty())
            .then(|| MeshBuffers::voxels(&self.device, "Dropped items mesh", mesh));
    }

    pub fn update_weapon_drops(
        &mut self,
        vertices: &[crate::weapon::WeaponVertex],
        indices: &[u32],
    ) {
        self.weapon_drop_mesh = (!indices.is_empty()).then(|| {
            MeshBuffers::new(
                &self.device,
                "Dropped A-545 mesh",
                bytemuck::cast_slice(vertices),
                indices,
            )
        });
    }

    pub fn update_effects(&mut self, vertices: &[EffectVertex]) {
        let count = vertices.len().min(MAX_EFFECT_VERTICES);
        if count > 0 {
            self.queue.write_buffer(
                &self.effects_buffer,
                0,
                bytemuck::cast_slice(&vertices[..count]),
            );
        }
        self.effects_count = count as u32;
    }

    pub fn set_appearance(&mut self, appearance: Appearance) {
        if self.character.appearance != appearance {
            let mesh = CharacterMesh::explorer(appearance);
            self.character.mesh = MeshBuffers::new(
                &self.device,
                "Character mesh",
                bytemuck::cast_slice(&mesh.vertices),
                &mesh.indices,
            );
            self.character.hands_start = mesh.hands_start;
            self.character.appearance = appearance;
        }
    }

    pub fn draw(&mut self, window: &Window, frame: Frame<'_>) -> Result<bool> {
        if !self.drawable {
            return Ok(false);
        }
        let surface_frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.drawable = false;
                self.resize(window.inner_size());
                if self.drawable {
                    window.request_redraw();
                }
                return Ok(false);
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(false),
            Err(error) => return Err(error).context("acquire next frame"),
        };

        let player = frame.player;
        let in_game = frame.hud.screen.in_game();
        let view = surface_frame.texture.create_view(&Default::default());
        let cloud_time = self.started.elapsed().as_secs_f32() % 3600.0;
        self.camera.write(
            &self.queue,
            &ViewUniform::new(&frame, &self.config, cloud_time),
        );
        self.character.pose.write(
            &self.queue,
            &player.joints.map(|joint| joint.to_cols_array_2d()),
        );
        self.shadow_pose.write(
            &self.queue,
            &player.shadow_joints.map(|joint| joint.to_cols_array_2d()),
        );
        self.prepare_remotes(frame.remotes);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Scene encoder"),
            });
        // The sun and the voxel world are static, so the world shadow map is only rendered
        // after world edits or a shadow quality change. Players are animated, so a light
        // player-only map is redrawn each frame when their shadows are enabled.
        let shadow_quality = frame.settings.shadow_quality();
        if shadow_quality > 0 {
            let resolution = shadow_resolution(shadow_quality);
            if self.shadow_size != resolution {
                let (view, players, binding) =
                    create_shadow_target(&self.device, &self.shadow_layout, resolution);
                self.shadow_map = view;
                self.player_shadow_map = players;
                self.shadow_binding = binding;
                self.shadow_size = resolution;
                self.shadow_valid = false;
            }
            if !self.shadow_valid {
                self.render_shadow_map(&mut encoder);
                self.shadow_valid = true;
            }
            if in_game && frame.settings.player_shadows {
                self.render_player_shadow_map(&mut encoder);
            }
        }
        {
            let mut pass = render_pass(
                &mut encoder,
                &view,
                Some(&self.depth),
                "Scene",
                wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            );
            pass.set_bind_group(0, &self.camera.binding, &[]);
            if frame.hud.screen.shows_menu_background() {
                pass.set_pipeline(&self.menu_background);
                pass.set_bind_group(1, &self.menu_background_texture, &[]);
                pass.draw(0..3, 0..1);
            } else {
                // Opaque geometry goes first so the full-screen volumetric sky only shades
                // pixels that are actually visible around it (depth-tested at the far plane).
                if let Some(mesh) = &self.mesh {
                    pass.set_pipeline(&self.world);
                    pass.set_bind_group(1, &self.shadow_binding, &[]);
                    mesh.draw(&mut pass, 0);
                }
                if let Some(mesh) = &self.drop_mesh {
                    pass.set_pipeline(&self.drop);
                    pass.set_bind_group(1, &self.shadow_binding, &[]);
                    mesh.draw(&mut pass, 0);
                }
                if let Some(mesh) = &self.weapon_drop_mesh {
                    pass.set_pipeline(&self.weapon_drop_pipeline);
                    pass.set_bind_group(1, &self.weapon.binding, &[]);
                    mesh.draw(&mut pass, 0);
                }
                if in_game {
                    self.draw_remote_players(&mut pass);
                }
                if in_game && !player.first_person {
                    self.character.draw(&mut pass, &self.character.pose, false);
                    self.draw_weapon(&mut pass, player);
                    self.draw_held(&mut pass, player.held_item);
                }
                pass.set_pipeline(&self.sky);
                pass.set_bind_group(1, &self.cloud_noise, &[]);
                pass.draw(0..3, 0..1);
                if in_game && !player.first_person {
                    self.draw_effects(&mut pass);
                    if frame.reticle {
                        self.draw_reticle(&mut pass);
                    }
                }
            }
        }

        if in_game && player.first_person {
            // Keep the scene color and clear depth so nearby walls do not cut into the hands.
            let mut pass = render_pass(
                &mut encoder,
                &view,
                Some(&self.depth),
                "First person",
                wgpu::LoadOp::Load,
            );
            pass.set_bind_group(0, &self.camera.binding, &[]);
            self.character.draw(&mut pass, &self.character.pose, true);
            self.draw_weapon(&mut pass, player);
            self.draw_held(&mut pass, player.held_item);
            self.draw_effects(&mut pass);
            if frame.reticle {
                self.draw_reticle(&mut pass);
            }
        }

        if in_game && (frame.effects.hurt > 0.0 || frame.effects.death > 0.0) {
            let mut pass = render_pass(
                &mut encoder,
                &view,
                None,
                "Player feedback",
                wgpu::LoadOp::Load,
            );
            pass.set_pipeline(&self.feedback);
            pass.set_bind_group(0, &self.camera.binding, &[]);
            pass.draw(0..3, 0..1);
        }

        if in_game
            && let Some(text) = frame.debug_text
            && self.debug_overlay.update(
                &self.device,
                &self.queue,
                &self.config,
                window.scale_factor(),
                text,
            )
        {
            let mut pass =
                render_pass(&mut encoder, &view, None, "Debug panel", wgpu::LoadOp::Load);
            self.debug_overlay.draw(&mut pass);
        }

        let layout = self.hud_layout(window.scale_factor(), frame.items.is_admin());
        let dragging_stack = self
            .hud_overlay
            .update(&self.device, &self.queue, &layout, &frame);
        {
            let mut pass = render_pass(&mut encoder, &view, None, "HUD", wgpu::LoadOp::Load);
            self.hud_overlay.draw(&mut pass);
        }
        let preview = match &frame.hud.screen {
            Screen::Inventory(inventory) => Some((
                layout.preview().inset(layout.menu_scale * 2.0),
                inventory.yaw,
            )),
            Screen::Creator(creator) => Some((
                layout.creator_preview().inset(layout.creator_scale * 2.0),
                creator.yaw,
            )),
            _ => None,
        };
        let (preview_alpha, preview_offset) = self.hud_overlay.preview_entrance();
        if let Some((viewport, yaw)) = preview {
            let viewport = Rect {
                origin: viewport.origin + preview_offset,
                ..viewport
            };
            self.preview.camera.write(
                &self.queue,
                &ViewUniform::preview(viewport, self.config.format.is_srgb(), preview_alpha),
            );
            let rotation = Mat4::from_rotation_y(yaw);
            let joints = self
                .preview
                .idle_joints
                .map(|joint| (rotation * joint).to_cols_array_2d());
            self.preview.pose.write(&self.queue, &joints);
            let mut pass = render_pass(
                &mut encoder,
                &view,
                Some(&self.depth),
                "Character preview",
                wgpu::LoadOp::Load,
            );
            pass.set_viewport(
                viewport.origin.x,
                viewport.origin.y,
                viewport.size.x,
                viewport.size.y,
                0.0,
                1.0,
            );
            pass.set_bind_group(0, &self.preview.camera.binding, &[]);
            self.character.draw_preview(&mut pass, &self.preview.pose);
        }
        if dragging_stack {
            let mut pass = render_pass(
                &mut encoder,
                &view,
                None,
                "Dragged inventory stack",
                wgpu::LoadOp::Load,
            );
            self.hud_overlay.draw_dragged_stack(&mut pass);
        }

        self.queue.submit([encoder.finish()]);
        window.pre_present_notify();
        surface_frame.present();
        Ok(true)
    }

    fn draw_weapon(&self, pass: &mut wgpu::RenderPass<'_>, player: &PlayerView) {
        if player.held_item.is_some_and(Item::is_rifle) {
            pass.set_pipeline(&self.weapon_pipeline);
            pass.set_bind_group(1, &self.weapon.binding, &[]);
            self.weapon.mesh.draw(pass, 0);
        }
    }

    fn draw_effects(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.effects_count == 0 {
            return;
        }
        pass.set_pipeline(&self.effects_pipeline);
        pass.set_vertex_buffer(0, self.effects_buffer.slice(..));
        pass.draw(0..self.effects_count, 0..1);
    }

    fn draw_held(&self, pass: &mut wgpu::RenderPass<'_>, item: Option<Item>) {
        if let Some(item) = item
            && let Some(index) = Item::ALL.iter().position(|&entry| entry == item)
            && let Some(mesh) = &self.held_meshes[index]
        {
            pass.set_pipeline(&self.held);
            pass.set_bind_group(1, &self.shadow_binding, &[]);
            mesh.draw(pass, 0);
        }
    }

    fn draw_reticle(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.reticle);
        let (width, height) = (self.config.width, self.config.height);
        let (cursor_width, cursor_height) = (width.min(24), height.min(24));
        pass.set_scissor_rect(
            (width - cursor_width) / 2,
            (height - cursor_height) / 2,
            cursor_width,
            cursor_height,
        );
        pass.draw(0..3, 0..1);
    }
}

struct Uniform {
    buffer: wgpu::Buffer,
    binding: wgpu::BindGroup,
}

impl Uniform {
    fn new(
        device: &wgpu::Device,
        label: &str,
        layout: &wgpu::BindGroupLayout,
        size: usize,
    ) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: size as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        Self { buffer, binding }
    }

    fn write(&self, queue: &wgpu::Queue, value: &impl Pod) {
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(value));
    }
}

fn uniform_layout(
    device: &wgpu::Device,
    label: &str,
    size: usize,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(size as u64),
            },
            count: None,
        }],
    })
}

fn render_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    depth: Option<&wgpu::TextureView>,
    label: &str,
    color: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: color,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: depth.map(|depth| wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        }),
        ..Default::default()
    })
}

const CLOUD_NOISE_SIZE: u32 = 512;
const CLOUD_NOISE_CELLS: u32 = 32;

fn periodic_value_noise(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let fx = x - xi as f32;
    let fy = y - yi as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let hash = |x: i32, y: i32| {
        let x = x.rem_euclid(period) as u32;
        let y = y.rem_euclid(period) as u32;
        let mut h = x.wrapping_mul(0x9e37_79b9) ^ y.wrapping_mul(0x85eb_ca6b) ^ seed;
        h ^= h >> 16;
        h = h.wrapping_mul(0x7feb_352d);
        h ^= h >> 15;
        h = h.wrapping_mul(0x846c_a68b);
        h ^= h >> 16;
        (h & 0xffff) as f32 / 65535.0
    };
    let a = hash(xi, yi);
    let b = hash(xi + 1, yi);
    let c = hash(xi, yi + 1);
    let d = hash(xi + 1, yi + 1);
    let top = a + (b - a) * ux;
    let bottom = c + (d - c) * ux;
    top + (bottom - top) * uy
}

fn cloud_noise_pixels() -> Vec<u8> {
    // RGBA channels hold independent periodic value noise at increasing frequencies, so a
    // single texture fetch gives a whole fbm octave set instead of dozens of hash evaluations.
    const FREQUENCIES: [u32; 4] = [1, 2, 4, 4];
    const SEEDS: [u32; 4] = [0x243f_6a88, 0x85a3_08d3, 0x1319_8a2e, 0x0370_7344];
    let size = CLOUD_NOISE_SIZE as usize;
    let cells = CLOUD_NOISE_CELLS as f32;
    let mut pixels = vec![0; size * size * 4];
    for py in 0..size {
        for px in 0..size {
            let base_x = (px as f32 + 0.5) * cells / size as f32;
            let base_y = (py as f32 + 0.5) * cells / size as f32;
            let texel = (py * size + px) * 4;
            for channel in 0..4 {
                let frequency = FREQUENCIES[channel];
                let period = (CLOUD_NOISE_CELLS * frequency) as i32;
                let value = periodic_value_noise(
                    base_x * frequency as f32,
                    base_y * frequency as f32,
                    period,
                    SEEDS[channel],
                );
                pixels[texel + channel] = (value * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    pixels
}

fn load_cloud_noise(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> Result<(wgpu::BindGroupLayout, wgpu::BindGroup)> {
    let pixels = cloud_noise_pixels();
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("Cloud noise texture"),
            size: wgpu::Extent3d {
                width: CLOUD_NOISE_SIZE,
                height: CLOUD_NOISE_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &pixels,
    );
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("Cloud noise sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Cloud noise layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Cloud noise binding"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(
                    &texture.create_view(&Default::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    });
    Ok((layout, binding))
}

fn load_menu_background(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    srgb: bool,
) -> Result<(wgpu::BindGroupLayout, wgpu::BindGroup)> {
    let bytes = include_bytes!("../../assets/menu-background.png");
    let mut reader = png::Decoder::new(Cursor::new(bytes))
        .read_info()
        .context("read menu background")?;
    let buffer_size = reader
        .output_buffer_size()
        .context("invalid background size")?;
    let mut pixels = vec![0; buffer_size];
    let image = reader
        .next_frame(&mut pixels)
        .context("decode menu background")?;
    ensure!(
        image.color_type == png::ColorType::Rgba && image.bit_depth == png::BitDepth::Eight,
        "menu background must be an 8-bit RGBA PNG"
    );
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("Menu background texture"),
            size: wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: if srgb {
                wgpu::TextureFormat::Rgba8UnormSrgb
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            },
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &pixels[..image.buffer_size()],
    );
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("Menu background sampler"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Menu background texture layout"),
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
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Menu background texture binding"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(
                    &texture.create_view(&Default::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    });
    Ok((layout, binding))
}

fn create_shadow_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Shadow map layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 6,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    })
}

fn create_shadow_texture(device: &wgpu::Device, label: &str, size: u32) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SHADOW_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn create_shadow_target(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    size: u32,
) -> (wgpu::TextureView, wgpu::TextureView, wgpu::BindGroup) {
    let world = create_shadow_texture(device, "Sun shadow map", size);
    let players = create_shadow_texture(device, "Player shadow map", size);
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("Shadow comparison sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    });
    let binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Shadow map binding"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(&world),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: wgpu::BindingResource::TextureView(&players),
            },
        ],
    });
    (world, players, binding)
}

fn depth_view(device: &wgpu::Device, config: &wgpu::SurfaceConfiguration) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("Scene depth"),
            size: wgpu::Extent3d {
                width: config.width,
                height: config.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default())
}
