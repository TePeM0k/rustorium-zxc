use std::{ops::Range, time::Instant};

use anyhow::Result;
use bytemuck::{Pod, Zeroable};
use glam::{Vec2, vec2};

use crate::{
    appearance::AppearancePart,
    hud::{DeathAction, Hud, HudLayout, InventoryDrag, Rect, Screen, SettingsMenu, SettingsPage},
    inventory::{Items, SLOT_COUNT, Slot, Stack},
    item::Item,
    menu::{CharacterCreator, Credits, MainMenu, MenuAction, NetworkMenu, WorldCreator, WorldMenu},
    player::{MAX_HEALTH, MAX_HUNGER, Vitals},
    scene::{GameMode, Terrain},
    settings::{Action, Settings, WindowMode},
    text_input::TextInput,
    voxel::Block,
};

use super::{
    Frame,
    hud_atlas::{ATLAS_SIZE, HudArt, Mask},
    ui_anim::{self, Section, UiAnimation},
};

const INK: u32 = 0xf2e5cf;
const SECONDARY: u32 = 0xc4b29a;
const BRASS: u32 = 0xbc9a69;
const ERROR: u32 = 0xf2a08b;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Quad {
    clip: [f32; 4],
    top: [f32; 4],
    bottom: [f32; 4],
    uv: [f32; 4],
    shape: [f32; 4],
}

pub(super) struct HudOverlay {
    pipeline: wgpu::RenderPipeline,
    binding: wgpu::BindGroup,
    instances: wgpu::Buffer,
    quads: Vec<Quad>,
    main_quad_count: u32,
    art: HudArt,
    anim: UiAnimation,
    /// Entrance transform of the panel drawn this frame, reused by the 3D preview.
    preview_alpha: f32,
    preview_offset: Vec2,
    srgb: bool,
}

impl HudOverlay {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<Self> {
        let (art, pixels) = HudArt::bake()?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("HUD shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("hud_overlay.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("HUD pipeline"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("hud_vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: size_of::<Quad>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4, 1 => Float32x4, 2 => Float32x4,
                        3 => Float32x4, 4 => Float32x4
                    ],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("hud_fs"),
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
        let size = wgpu::Extent3d {
            width: ATLAS_SIZE as u32,
            height: ATLAS_SIZE as u32,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("HUD masks"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width),
                rows_per_image: None,
            },
            size,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("HUD mask sampler"),
            min_filter: wgpu::FilterMode::Linear,
            mag_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("HUD mask binding"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &texture.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        Ok(Self {
            pipeline,
            binding,
            instances: instance_buffer(device, 128 * size_of::<Quad>()),
            quads: Vec::with_capacity(128),
            main_quad_count: 0,
            art,
            anim: UiAnimation::new(),
            preview_alpha: 1.0,
            preview_offset: Vec2::ZERO,
            srgb: format.is_srgb(),
        })
    }

    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &HudLayout,
        frame: &Frame<'_>,
    ) -> bool {
        self.quads.clear();
        let hud = frame.hud;
        self.anim.begin(ui_anim::screen_key(&hud.screen), frame.now);
        let section = match &hud.screen {
            Screen::Settings(menu) => Some(Section {
                key: menu.page as u64,
                order: menu.page as i32,
            }),
            _ => None,
        };
        self.anim.begin_section(section, frame.now);
        let mut canvas = Canvas {
            quads: &mut self.quads,
            art: &self.art,
            anim: &mut self.anim,
            screen: layout.screen,
            now: frame.now,
            srgb: self.srgb,
            alpha: 1.0,
            offset: Vec2::ZERO,
        };
        let admin = frame.items.is_admin();
        let vitals = frame.player.vitals;
        let mut dragged = None;
        if vitals.is_dead() {
            canvas.death(hud, layout);
        } else {
            match &hud.screen {
                Screen::Menu(menu) => canvas.main_menu(hud, layout, *menu),
                Screen::Credits(credits) => canvas.credits(hud, layout, *credits, frame.now),
                Screen::Creator(creator) => canvas.creator(hud, layout, creator),
                Screen::Worlds(menu) => canvas.worlds(hud, layout, menu),
                Screen::Network(menu) => canvas.network(hud, layout, menu),
                Screen::WorldCreator(creator) => canvas.world_creator(hud, layout, creator),
                Screen::Settings(menu) => canvas.settings(hud, layout, menu, frame.settings),
                Screen::Inventory(inventory) => {
                    canvas.hotbar(hud, layout, frame.items, frame.settings);
                    if !admin {
                        canvas.vitals(vitals, layout);
                    }
                    if hud.chat.recent(frame.now) {
                        canvas.chat(hud, layout, false);
                    }
                    if let Some(InventoryDrag::Slot(slot)) = inventory.drag {
                        dragged = Some(slot);
                    }
                    canvas.inventory(hud, layout, frame.items, dragged);
                }
                screen => {
                    canvas.hotbar(hud, layout, frame.items, frame.settings);
                    if !admin {
                        canvas.vitals(vitals, layout);
                    }
                    let open = matches!(screen, Screen::Chat { .. });
                    if open || matches!(screen, Screen::Game) && hud.chat.recent(frame.now) {
                        canvas.chat(hud, layout, open);
                    }
                    if frame.reticle && frame.mining_progress > 0.0 {
                        canvas.mining_progress(frame.mining_progress);
                    }
                }
            }
        }
        self.preview_alpha = canvas.alpha;
        self.preview_offset = canvas.offset;
        canvas.alpha = 1.0;
        canvas.offset = Vec2::ZERO;
        if hud.save_failed {
            canvas.save_error(layout.hotbar_scale);
        }
        self.main_quad_count = canvas.quads.len() as u32;
        if let Some(slot) = dragged
            && let Some(stack) = frame.items.stack(slot)
            && let Some(cursor) = hud.cursor
        {
            canvas.dragged_stack(stack, cursor, layout, admin);
        }
        self.anim.finish();
        let data: &[u8] = bytemuck::cast_slice(&self.quads);
        if data.len() as u64 > self.instances.size() {
            self.instances = instance_buffer(device, data.len().next_power_of_two());
        }
        queue.write_buffer(&self.instances, 0, data);
        self.main_quad_count < self.quads.len() as u32
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_quads(pass, 0..self.main_quad_count);
    }

    pub fn draw_dragged_stack(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_quads(pass, self.main_quad_count..self.quads.len() as u32);
    }

    /// Whether menu easing still needs another frame.
    pub fn ui_animating(&self) -> bool {
        self.anim.animating()
    }

    /// Opacity and slide of the current panel, so the 3D character preview fades
    /// and moves together with its stage.
    pub fn preview_entrance(&self) -> (f32, Vec2) {
        (self.preview_alpha, self.preview_offset)
    }

    fn draw_quads(&self, pass: &mut wgpu::RenderPass<'_>, quads: Range<u32>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.binding, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.draw(0..6, quads);
    }
}

fn instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("HUD quads"),
        size: capacity as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

struct Canvas<'a> {
    quads: &'a mut Vec<Quad>,
    art: &'a HudArt,
    anim: &'a mut UiAnimation,
    screen: Vec2,
    now: Instant,
    srgb: bool,
    /// Opacity and vertical slide shared by every quad of an opening panel.
    alpha: f32,
    offset: Vec2,
}

impl Canvas<'_> {
    fn enter(&mut self, scale: f32) {
        let enter = self.anim.enter(scale, self.now);
        self.alpha = enter.alpha;
        self.offset = enter.offset;
    }

    /// Applies the settings-page transition to the content only. Returns the
    /// panel transform so the tabs and footer can stay put while it plays.
    fn begin_content(&mut self) -> (f32, Vec2) {
        let enter = self.anim.section_enter(self.now);
        let saved = (self.alpha, self.offset);
        self.alpha *= enter.alpha;
        self.offset += enter.offset;
        saved
    }

    fn end_content(&mut self, saved: (f32, Vec2)) {
        (self.alpha, self.offset) = saved;
    }

    fn dim(&mut self) {
        // The backdrop is already dark while a panel fades in. Fading it from
        // zero as well would flash the world bright through the sides.
        let (alpha, offset) = (self.alpha, std::mem::take(&mut self.offset));
        self.alpha = 1.0;
        self.gradient(
            Rect {
                origin: Vec2::ZERO,
                size: self.screen,
            },
            0.0,
            [0x171410, 0x0e0c0b],
            0.76,
            0.0,
        );
        self.alpha = alpha;
        self.offset = offset;
    }

    fn panel(&mut self, panel: Rect, s: f32) {
        let shadow = Rect {
            origin: panel.origin + vec2(-3.0, 5.0) * s,
            size: panel.size + vec2(6.0, 0.0) * s,
        };
        self.gradient(shadow, 12.0 * s, [0x0b0908; 2], 0.74, 0.0);
        self.gradient(panel, 10.0 * s, [0x907450, 0x514031], 1.0, 0.05);
        self.gradient(panel.inset(s), 9.0 * s, [0x352d26, 0x211d1a], 1.0, 0.07);
    }

    fn inventory(&mut self, hud: &Hud, layout: &HudLayout, items: &Items, dragged: Option<Slot>) {
        let s = layout.menu_scale;
        self.enter(s);
        let rect = |x, y, w, h| layout.menu_rect(x, y, w, h);
        let point = |x, y| layout.menu_point(x, y);
        let hovered = |rect: Rect| hud.cursor.is_some_and(|cursor| rect.contains(cursor));
        self.panel(layout.menu, s);
        self.panel(layout.inventory_hotbar, s);

        self.label(self.art.title, point(26.0, 33.0), s, INK);
        self.fill(rect(26.0, 65.0, 604.0, 1.0), 0.0, 0x5c4b38);
        self.fill(rect(377.0, 87.0, 1.0, 256.0), 0.0, 0x4b3d32);
        self.label(self.art.equipment, point(26.0, 89.0), s, INK);
        self.label(self.art.backpack, point(400.0, 89.0), s, INK);

        for (row, icon) in self.art.armor_icons.into_iter().enumerate() {
            let armor = layout.equipment_slot(0, row);
            self.slot(armor, s, false, hovered(armor));
            self.stamp(icon, armor.center(), s, BRASS);
            let extra = layout.equipment_slot(1, row);
            self.slot(extra, s, false, hovered(extra));
        }

        let stage = layout.preview();
        self.preview_stage(stage, s, hovered(stage));

        for item_slot in Slot::all() {
            let slot = layout.item_slot(item_slot);
            let active = item_slot == Slot::Hotbar(hud.active_slot);
            self.slot(slot, s, active, hovered(slot));
            if dragged != Some(item_slot)
                && let Some(stack) = items.stack(item_slot)
            {
                self.stack(stack, slot, s, items.is_admin());
            }
            if let Slot::Hotbar(index) = item_slot {
                self.slot_number(slot, s, index, active);
            }
        }

        let trash = layout.trash_slot();
        let ready = dragged.is_some() && hovered(trash);
        self.slot(trash, s, ready, hovered(trash));
        let color = if ready { 0xf2a08b } else { 0xbf8775 };
        self.stamp(
            self.art.trash,
            trash.center() - vec2(0.0, 8.0 * s),
            1.1 * s,
            color,
        );
        self.centered_text(
            "Удалить",
            trash.center() + vec2(0.0, 16.0 * s),
            0.78 * s,
            if ready { INK } else { SECONDARY },
        );

        self.fill(rect(26.0, 359.0, 604.0, 1.0), 0.0, 0x4b3d32);
        self.keycap(self.art.mouse_key, rect(26.0, 370.0, 36.0, 21.0), s);
        self.label(self.art.drag, point(71.0, 380.5), s, SECONDARY);
        self.text_keycap("Esc", rect(531.0, 370.0, 33.0, 21.0), s);
        self.label(self.art.close, point(573.0, 380.5), s, SECONDARY);
        if items.is_admin() {
            let panel = layout.catalog;
            self.panel(panel, s);
            self.centered_text(
                "Все предметы",
                panel.origin + vec2(panel.size.x * 0.5, 33.0 * s),
                1.37 * s,
                INK,
            );
            self.fill(
                Rect {
                    origin: panel.origin + vec2(15.0, 52.0) * s,
                    size: vec2(panel.size.x - 30.0 * s, s),
                },
                0.0,
                0x5c4b38,
            );
            let selected = items.hotbar(hud.active_slot).map(|stack| stack.item);
            for (index, item) in Item::ALL.into_iter().enumerate() {
                let slot = layout.catalog_slot(index);
                self.slot(slot, s, selected == Some(item), hovered(slot));
                self.item_icon(item, slot.origin + vec2(18.0, 20.0) * s, 22.0 * s);
                self.text(
                    item.name(),
                    slot.origin + vec2(34.0, 25.0) * s,
                    0.62 * s,
                    INK,
                );
            }
            self.centered_text(
                "В активный слот",
                panel.origin + vec2(panel.size.x * 0.5, 373.0 * s),
                0.82 * s,
                SECONDARY,
            );
        }
    }

    fn hotbar(&mut self, hud: &Hud, layout: &HudLayout, items: &Items, settings: &Settings) {
        let bar = layout.hotbar;
        let s = layout.hotbar_scale;
        let shadow = Rect {
            origin: bar.origin + vec2(0.0, 3.0 * s),
            ..bar
        };
        self.gradient(shadow, 7.0 * s, [0x0a0908; 2], 0.65, 0.0);
        self.gradient(bar, 6.0 * s, [0x7c6348, 0x4b3c31], 1.0, 0.06);
        self.gradient(bar.inset(s), 5.0 * s, [0x302820, 0x1c1917], 1.0, 0.08);
        for index in 0..SLOT_COUNT {
            let slot = layout.hotbar_slot(index);
            let active = index == hud.active_slot;
            self.slot(slot, s, active, false);
            if let Some(stack) = items.hotbar(index) {
                self.stack(stack, slot, s, items.is_admin());
            }
            self.slot_number(slot, s, index, active);
        }
        if matches!(hud.screen, Screen::Game) {
            let floor = if items.is_admin() { bar } else { layout.vitals };
            let mut origin = floor.origin - vec2(0.0, 29.0 * s);
            for action in [Action::Inventory, Action::Chat] {
                let name = settings.bindings.button(action).name();
                let key_width = 13.0 + self.text_width(&name) * 0.70;
                let hint_width = key_width + 18.0 + self.text_width(action.label()) * 0.78;
                let hint = Rect {
                    origin,
                    size: vec2(hint_width, 23.0) * s,
                };
                self.gradient(hint, 4.0 * s, [0x25201a, 0x1b1714], 0.95, 0.0);
                self.text_keycap(
                    &name,
                    Rect {
                        origin: origin + vec2(4.0, 3.0) * s,
                        size: vec2(key_width, 17.0) * s,
                    },
                    s,
                );
                self.text(
                    action.label(),
                    origin + vec2(key_width + 9.0, 16.0) * s,
                    0.78 * s,
                    INK,
                );
                origin.x += (hint_width + 6.0) * s;
            }
        }
    }

    fn slot_number(&mut self, slot: Rect, s: f32, index: usize, active: bool) {
        self.label(
            self.art.digits[index + 1],
            slot.origin + vec2(6.0, 11.0) * s,
            s,
            if active { 0xf9dca7 } else { SECONDARY },
        );
    }

    fn dragged_stack(&mut self, stack: Stack, cursor: Vec2, layout: &HudLayout, infinite: bool) {
        let s = layout.menu_scale;
        let size = Vec2::splat(48.0 * s);
        let rect = Rect {
            origin: (cursor + vec2(8.0, 8.0) * s).min(layout.screen - size),
            size,
        };
        self.slot(rect, s, false, true);
        self.stack(stack, rect, s, infinite);
    }

    fn stack(&mut self, stack: Stack, rect: Rect, s: f32, infinite: bool) {
        self.item_icon(stack.item, rect.center(), rect.size.x * 0.76);
        let count = if infinite {
            "∞".to_string()
        } else {
            stack.count.to_string()
        };
        let scale = 0.79 * s;
        let width = self.text_width(&count) * scale;
        let baseline = rect.origin + rect.size - vec2(width + 4.0 * s, 4.0 * s);
        self.text(&count, baseline + s, scale, 0x17110e);
        self.text(&count, baseline, scale, INK);
    }

    fn item_icon(&mut self, item: Item, center: Vec2, side: f32) {
        match item {
            Item::Block(block) => self.cube(block, center, side),
            Item::Pickaxe(pickaxe) => {
                let scale = side / 24.0;
                self.stamp(self.art.pickaxe_handle, center, scale, 0x8a5f3b);
                self.stamp(self.art.pickaxe_head, center, scale, pickaxe.head_color());
            }
            Item::Rifle => self.rifle(center, side),
        }
    }

    fn rifle(&mut self, center: Vec2, side: f32) {
        let scale = side / 24.0;
        let part = |x: f32, y: f32, width: f32, height: f32| Rect {
            origin: center + vec2(x, y) * scale,
            size: vec2(width, height) * scale,
        };
        self.fill(part(-12.0, -2.2, 6.0, 4.2), 0.8 * scale, 0x4a3a2c);
        self.fill(part(-7.2, -2.8, 2.4, 4.4), 0.5 * scale, 0x35302b);
        self.fill(part(-6.4, -3.1, 10.4, 5.6), 0.9 * scale, 0x34393b);
        self.fill(part(-2.6, 1.8, 3.2, 5.0), 0.4 * scale, 0x292d2f);
        self.fill(part(3.8, -1.9, 2.6, 2.6), 0.3 * scale, 0x282b2c);
        self.fill(part(3.4, -1.5, 8.2, 2.1), 0.5 * scale, 0x4d5254);
        self.fill(part(10.6, -1.2, 2.0, 1.5), 0.2 * scale, 0x2c3032);
        self.fill(part(-1.0, -3.9, 4.2, 1.1), 0.2 * scale, 0x25292b);
    }

    fn cube(&mut self, block: Block, center: Vec2, side: f32) {
        let size = Vec2::splat(side);
        let rect = Rect {
            origin: center - size * 0.5,
            size,
        };
        for (mask, color) in self.art.cube.into_iter().zip(block.icon_colors()) {
            self.mask(rect, mask, color, 1.0);
        }
    }

    fn main_menu(&mut self, hud: &Hud, layout: &HudLayout, menu: MainMenu) {
        let (panel, s) = layout.main_menu_panel(menu.in_game);
        self.enter(s);
        if menu.in_game {
            self.dim();
        }
        self.panel(panel, s);
        let title = if menu.in_game {
            "Пауза"
        } else {
            "RUSTORIUM"
        };
        self.centered_text(
            title,
            vec2(panel.center().x, panel.origin.y + 49.0 * s),
            2.22 * s,
            INK,
        );
        self.fill(
            Rect {
                origin: panel.origin + vec2(44.0, 77.0) * s,
                size: vec2(panel.size.x - 88.0 * s, s),
            },
            0.0,
            0x5c4b38,
        );
        for (index, &action) in MenuAction::available(menu.in_game).iter().enumerate() {
            let button = layout.main_menu_button(index);
            self.menu_button(
                button,
                s,
                action.label(menu.in_game),
                menu.selected == action,
                hud,
            );
        }
    }

    fn credits(&mut self, hud: &Hud, layout: &HudLayout, credits: Credits, now: Instant) {
        let panel = layout.credits;
        let s = layout.credits_scale;
        self.enter(s);
        self.dim();
        self.panel(panel, s);
        self.centered_text(
            "Разработчики",
            vec2(panel.center().x, panel.origin.y + 44.0 * s),
            1.95 * s,
            INK,
        );
        let area = layout.credits_area();
        self.slot(area, s, false, false);
        let distance = credits.distance(now);
        for (offset, text, heading) in Credits::LINES {
            let top = Credits::VIEW_HEIGHT + offset - distance;
            let edge = top.min(Credits::VIEW_HEIGHT - top);
            if edge <= 16.0 {
                continue;
            }
            let opacity = ((edge - 16.0) / 24.0).min(1.0);
            let scale = if heading { 1.35 } else { 1.10 };
            let origin = vec2(
                area.center().x - self.text_width(text) * scale * s * 0.5,
                area.origin.y + (top + 5.0) * s,
            );
            self.text_opacity(
                text,
                origin,
                scale * s,
                if heading { BRASS } else { INK },
                opacity,
            );
        }
        self.menu_button(layout.credits_back(), s, "Назад", false, hud);
    }

    fn creator(&mut self, hud: &Hud, layout: &HudLayout, creator: &CharacterCreator) {
        let panel = layout.creator;
        let s = layout.creator_scale;
        self.enter(s);
        let hovered = |rect: Rect| hud.cursor.is_some_and(|point| rect.contains(point));
        self.panel(panel, s);
        self.text(
            creator.title(),
            panel.origin + vec2(24.0, 53.0) * s,
            1.95 * s,
            INK,
        );
        self.fill(
            Rect {
                origin: panel.origin + vec2(24.0, 73.0) * s,
                size: vec2(602.0, 1.0) * s,
            },
            0.0,
            0x5c4b38,
        );
        let stage = layout.creator_preview();
        self.preview_stage(stage, s, hovered(stage));
        self.centered_text(
            "Перетащите для поворота",
            vec2(stage.center().x, panel.origin.y + 412.0 * s),
            0.83 * s,
            SECONDARY,
        );
        for part in AppearancePart::ALL {
            let option = layout.creator_option(part);
            self.text(
                part.label(),
                vec2(panel.origin.x + 280.0 * s, option.center().y + 5.0 * s),
                s,
                INK,
            );
            self.slot(option, s, false, false);
            self.centered_text(
                creator.appearance.option_label(part),
                option.center(),
                s,
                INK,
            );
            for (step, symbol) in [(-1, "<"), (1, ">")] {
                self.menu_button(layout.creator_arrow(part, step), s, symbol, false, hud);
            }
        }

        let field = layout.creator_name();
        self.text("Имя персонажа", field.origin - vec2(0.0, 8.0 * s), s, INK);
        self.slot(field, s, true, hovered(field));
        self.input_text(
            &creator.name,
            field.origin + vec2(12.0, 24.0) * s,
            s,
            field.size.x / s - 24.0,
            "Введите имя",
        );

        self.menu_button(layout.creator_back(), s, "Назад", false, hud);
        let save = layout.creator_save();
        let enabled = creator.can_save();
        self.slot(save, s, enabled, enabled && hovered(save));
        self.centered_text(
            "Сохранить",
            save.center(),
            1.13 * s,
            if enabled { INK } else { SECONDARY },
        );
        if let Some(error) = creator.error {
            self.text(
                error,
                panel.origin + vec2(144.0, 453.0) * s,
                0.87 * s,
                ERROR,
            );
        }
    }

    fn worlds(&mut self, hud: &Hud, layout: &HudLayout, menu: &WorldMenu) {
        let panel = layout.worlds;
        let s = layout.worlds_scale;
        self.enter(s);
        let hovered = |rect: Rect| hud.cursor.is_some_and(|point| rect.contains(point));
        self.panel(panel, s);
        self.text("Миры", panel.origin + vec2(24.0, 46.0) * s, 1.95 * s, INK);
        self.text(
            &format!("Персонаж — {}", menu.character_name),
            panel.origin + vec2(24.0, 71.0) * s,
            0.9 * s,
            SECONDARY,
        );
        self.menu_button(layout.worlds_character(), s, "Персонаж", false, hud);
        self.fill(
            Rect {
                origin: panel.origin + vec2(24.0, 85.0) * s,
                size: vec2(panel.size.x - 48.0 * s, s),
            },
            0.0,
            0x5c4b38,
        );

        for (row, world) in menu.visible_worlds().iter().enumerate() {
            let button = layout.worlds_row(row);
            let selected = menu.selected == Some(menu.page * WorldMenu::PAGE_SIZE + row);
            self.slot(button, s, selected, hovered(button));
            self.text(
                &world.settings.name,
                button.origin + vec2(13.0, 17.0) * s,
                1.04 * s,
                INK,
            );
            self.text(
                &format!(
                    "{} · {}",
                    world.settings.terrain.label(),
                    world.settings.mode.label()
                ),
                button.origin + vec2(13.0, 34.0) * s,
                0.81 * s,
                SECONDARY,
            );
            self.centered_text(
                ">",
                vec2(
                    button.origin.x + button.size.x - 21.0 * s,
                    button.center().y,
                ),
                1.14 * s,
                BRASS,
            );
        }
        if menu.worlds.is_empty() && menu.error.is_none() {
            self.centered_text(
                "Создайте первый мир",
                vec2(panel.center().x, panel.origin.y + 208.0 * s),
                s,
                SECONDARY,
            );
        }
        if menu.page_count() > 1 {
            for (step, symbol) in [(-1, "<"), (1, ">")] {
                let button = layout.worlds_page_button(step);
                let enabled = menu.page_in_direction(step).is_some();
                self.slot(button, s, false, enabled && hovered(button));
                self.centered_text(
                    symbol,
                    button.center(),
                    s,
                    if enabled { INK } else { SECONDARY },
                );
            }
            self.centered_text(
                &format!("{} / {}", menu.page + 1, menu.page_count()),
                vec2(panel.center().x, layout.worlds_page_button(-1).center().y),
                0.88 * s,
                SECONDARY,
            );
        }
        if let Some(error) = menu.error {
            self.text(error, panel.origin + vec2(24.0, 355.0) * s, 0.88 * s, ERROR);
        }
        self.menu_button(layout.worlds_back(), s, "Назад", false, hud);
        self.menu_button(
            layout.worlds_new(),
            s,
            "Новый мир",
            menu.selected.is_none(),
            hud,
        );
    }

    fn network(&mut self, hud: &Hud, layout: &HudLayout, menu: &NetworkMenu) {
        let panel = layout.network;
        let s = layout.network_scale;
        self.enter(s);
        let hovered = |rect: Rect| hud.cursor.is_some_and(|point| rect.contains(point));
        self.panel(panel, s);
        self.text(
            "Сетевая игра",
            panel.origin + vec2(24.0, 46.0) * s,
            1.95 * s,
            INK,
        );
        self.text(
            "Миры с мультиплеером, запущенные в локальной сети",
            panel.origin + vec2(24.0, 71.0) * s,
            0.9 * s,
            SECONDARY,
        );
        self.fill(
            Rect {
                origin: panel.origin + vec2(24.0, 85.0) * s,
                size: vec2(panel.size.x - 48.0 * s, s),
            },
            0.0,
            0x5c4b38,
        );

        for (row, world) in menu.visible_worlds().iter().enumerate() {
            let button = layout.network_row(row);
            let selected = menu.selected == Some(menu.page * NetworkMenu::PAGE_SIZE + row);
            self.slot(button, s, selected, hovered(button));
            self.text(
                &world.settings.name,
                button.origin + vec2(13.0, 17.0) * s,
                1.04 * s,
                INK,
            );
            self.text(
                &format!(
                    "{} · {} · игроков: {}/{}",
                    world.settings.terrain.label(),
                    world.settings.mode.label(),
                    world.players,
                    world.max_players
                ),
                button.origin + vec2(13.0, 34.0) * s,
                0.81 * s,
                SECONDARY,
            );
            self.centered_text(
                ">",
                vec2(
                    button.origin.x + button.size.x - 21.0 * s,
                    button.center().y,
                ),
                1.14 * s,
                BRASS,
            );
        }
        if menu.worlds.is_empty() {
            let message = if menu.connecting {
                "Подключение к миру..."
            } else {
                "Поиск миров в локальной сети..."
            };
            self.centered_text(
                message,
                vec2(panel.center().x, panel.origin.y + 208.0 * s),
                s,
                SECONDARY,
            );
        }
        if menu.page_count() > 1 {
            for (step, symbol) in [(-1, "<"), (1, ">")] {
                let button = layout.network_page_button(step);
                let enabled = menu.page_in_direction(step).is_some();
                self.slot(button, s, false, enabled && hovered(button));
                self.centered_text(
                    symbol,
                    button.center(),
                    s,
                    if enabled { INK } else { SECONDARY },
                );
            }
            self.centered_text(
                &format!("{} / {}", menu.page + 1, menu.page_count()),
                vec2(panel.center().x, layout.network_page_button(-1).center().y),
                0.88 * s,
                SECONDARY,
            );
        }
        if menu.connecting {
            self.text(
                "Подключение к миру...",
                panel.origin + vec2(24.0, 355.0) * s,
                0.88 * s,
                SECONDARY,
            );
        } else if let Some(error) = &menu.error {
            self.text(error, panel.origin + vec2(24.0, 355.0) * s, 0.88 * s, ERROR);
        }
        self.menu_button(layout.network_back(), s, "Назад", false, hud);
        let hint = "Список обновляется автоматически";
        let hint_scale = 0.82 * s;
        self.text(
            hint,
            vec2(
                panel.origin.x + panel.size.x - 24.0 * s - self.text_width(hint) * hint_scale,
                panel.origin.y + 392.0 * s,
            ),
            hint_scale,
            SECONDARY,
        );
    }

    fn world_creator(&mut self, hud: &Hud, layout: &HudLayout, creator: &WorldCreator) {
        let panel = layout.world_creator;
        let s = layout.world_creator_scale;
        self.enter(s);
        let point = |x, y| panel.origin + vec2(x, y) * s;
        let hovered = |rect: Rect| hud.cursor.is_some_and(|point| rect.contains(point));
        self.dim();
        self.panel(panel, s);
        self.text("Создание мира", point(24.0, 48.0), 1.95 * s, INK);
        self.fill(
            Rect {
                origin: point(24.0, 67.0),
                size: vec2(panel.size.x - 48.0 * s, s),
            },
            0.0,
            0x5c4b38,
        );

        let field = layout.world_creator_name();
        self.text("Название мира", point(24.0, 98.0), s, INK);
        self.slot(field, s, true, hovered(field));
        self.input_text(
            &creator.name,
            field.origin + vec2(12.0, 23.0) * s,
            s,
            field.size.x / s - 24.0,
            "Введите название",
        );
        self.text("Местность", point(24.0, 172.0), s, INK);
        for option in Terrain::ALL {
            self.menu_button(
                layout.world_creator_terrain(option),
                s,
                option.label(),
                creator.terrain == option,
                hud,
            );
        }
        self.text("Режим игры", point(24.0, 240.0), s, INK);
        for option in GameMode::ALL {
            self.menu_button(
                layout.world_creator_mode(option),
                s,
                option.label(),
                creator.mode == option,
                hud,
            );
        }
        self.text("Сетевая игра", point(24.0, 308.0), s, INK);
        for (enabled, label) in [(false, "Выключена"), (true, "Включена")] {
            self.menu_button(
                layout.world_creator_multiplayer(enabled),
                s,
                label,
                creator.multiplayer == enabled,
                hud,
            );
        }

        self.menu_button(layout.world_creator_back(), s, "Назад", false, hud);
        let create = layout.world_creator_create();
        let enabled = creator.can_create();
        self.slot(create, s, enabled, enabled && hovered(create));
        self.centered_text(
            "Создать мир",
            create.center(),
            1.13 * s,
            if enabled { INK } else { SECONDARY },
        );
        if let Some(error) = creator.error {
            self.text(error, point(24.0, 360.0), 0.78 * s, ERROR);
        }
    }

    fn save_error(&mut self, s: f32) {
        let banner = Rect {
            origin: vec2(self.screen.x * 0.5 - 200.0 * s, 12.0 * s),
            size: vec2(400.0, 32.0) * s,
        };
        self.panel(banner, s);
        self.centered_text(
            "Не удалось сохранить мир. Повторите попытку.",
            banner.center(),
            0.88 * s,
            ERROR,
        );
    }

    fn preview_stage(&mut self, stage: Rect, scale: f32, hovered: bool) {
        self.slot(stage, scale, false, hovered);
        self.mask(stage.inset(2.0 * scale), self.art.glow, 0x755c41, 0.30);
        let floor = Rect {
            origin: vec2(
                stage.center().x - 55.0 * scale,
                stage.origin.y + stage.size.y - 27.0 * scale,
            ),
            size: vec2(110.0, 21.0) * scale,
        };
        self.mask(floor, self.art.glow, 0x050404, 0.78);
    }

    fn menu_button(&mut self, button: Rect, s: f32, text: &str, selected: bool, hud: &Hud) {
        let hovered = hud.cursor.is_some_and(|point| button.contains(point));
        self.slot(button, s, selected, hovered);
        self.centered_text(text, button.center(), 1.13 * s, INK);
    }

    fn settings(
        &mut self,
        hud: &Hud,
        layout: &HudLayout,
        menu: &SettingsMenu,
        settings: &Settings,
    ) {
        let s = layout.settings_scale;
        self.enter(s);
        let hovered = |rect: Rect| hud.cursor.is_some_and(|point| rect.contains(point));
        self.dim();
        self.panel(layout.settings, s);
        self.text(
            "Настройки",
            layout.settings.origin + vec2(24.0, 48.0) * s,
            1.84 * s,
            INK,
        );
        for page in SettingsPage::ALL {
            let tab = layout.settings_tab(page);
            self.slot(tab, s, menu.page == page, hovered(tab));
            self.centered_text(page.label(), tab.center(), s, INK);
        }
        // Only the page body fades and slides; the frame and tabs stay put.
        let content = self.begin_content();
        for &slider in menu.page.sliders() {
            let row = layout.slider_row(slider);
            self.slot(row, s, menu.slider == Some(slider), hovered(row));
            let track = layout.slider_track(slider);
            let baseline = row.origin + vec2(18.0, if slider.compact() { 18.0 } else { 24.0 }) * s;
            self.text(slider.label(), baseline, 1.04 * s, INK);
            let value = slider.format_value(settings.value(slider));
            self.text(
                &value,
                vec2(
                    track.origin.x + track.size.x - self.text_width(&value) * s,
                    baseline.y,
                ),
                s,
                INK,
            );
            self.fill(track, 3.0 * s, 0x120f0d);
            let value_width = track.size.x * settings.fraction(slider);
            if value_width > 0.0 {
                self.fill(
                    Rect {
                        size: vec2(value_width, track.size.y),
                        ..track
                    },
                    2.0 * s,
                    0xb78c56,
                );
            }
            let knob = Rect {
                origin: track.origin + vec2(value_width - 5.0 * s, -4.0 * s),
                size: vec2(10.0, 14.0) * s,
            };
            self.fill(knob, 3.0 * s, 0xe9c896);
        }
        if menu.page == SettingsPage::Graphics {
            self.text(
                "Вариант окна",
                layout.settings.origin + vec2(28.0, 111.0) * s,
                1.04 * s,
                INK,
            );
            for mode in WindowMode::ALL {
                let button = layout.settings_window_mode(mode);
                self.slot(button, s, settings.window_mode == mode, hovered(button));
                self.centered_text(mode.label(), button.center(), 1.0 * s, INK);
            }
            for (rect, label, active, caption) in [
                (
                    layout.settings_vsync(),
                    "V-Sync",
                    settings.vsync,
                    if settings.vsync {
                        "Включена"
                    } else {
                        "Выключена"
                    },
                ),
                (
                    layout.settings_clouds(),
                    "Облака",
                    settings.clouds,
                    if settings.clouds {
                        "Включены"
                    } else {
                        "Выключены"
                    },
                ),
                (
                    layout.settings_player_shadows(),
                    "Тени игроков",
                    settings.player_shadows,
                    if settings.player_shadows {
                        "Вкл"
                    } else {
                        "Выкл"
                    },
                ),
            ] {
                self.slot(rect, s, active, hovered(rect));
                self.text(label, rect.origin + vec2(16.0, 22.0) * s, 1.0 * s, INK);
                let x = rect.origin.x + rect.size.x - 16.0 * s - self.text_width(caption) * s;
                self.text(caption, vec2(x, rect.origin.y + 22.0 * s), s, INK);
            }
        }
        if menu.page == SettingsPage::Keys {
            for action in Action::ALL {
                let row = layout.key_row(action);
                let waiting = menu.binding == Some(action);
                self.slot(row, s, waiting, hovered(row));
                self.text(
                    action.label(),
                    row.origin + vec2(9.0, 16.5) * s,
                    0.88 * s,
                    INK,
                );
                let caption = if waiting {
                    "…".into()
                } else {
                    settings.bindings.button(action).name()
                };
                self.text_keycap(
                    &caption,
                    Rect {
                        origin: row.origin + vec2(190.0, 3.5) * s,
                        size: vec2(108.0, 17.0) * s,
                    },
                    s,
                );
            }
            let hint = if menu.invalid_key {
                "Эту клавишу нельзя назначить. Попробуйте другую."
            } else if menu.binding.is_some() {
                "Нажмите клавишу или кнопку мыши. Esc — отмена."
            } else {
                "Нажмите на действие, чтобы сменить клавишу."
            };
            self.text(
                hint,
                layout.settings.origin + vec2(143.0, 468.0) * s,
                0.86 * s,
                SECONDARY,
            );
        }
        self.end_content(content);
        self.fill(layout.settings_rect(24.0, 433.0, 618.0, 1.0), 0.0, 0x5c4b38);
        let back = layout.settings_back();
        self.slot(back, s, false, hovered(back));
        self.centered_text("Назад", back.center(), 0.94 * s, INK);
    }

    fn chat(&mut self, hud: &Hud, layout: &HudLayout, open: bool) {
        let input = layout.chat_input;
        let s = layout.chat_scale;
        let width = input.size.x / s - 20.0;
        let count = if open { 8 } else { 4 };
        let skip = if open { hud.chat.scroll } else { 0 };
        let rows: Vec<_> = hud
            .chat
            .messages()
            .iter()
            .rev()
            .skip(skip)
            .flat_map(|message| {
                let color = if message.system { 0xf0c486 } else { INK };
                self.wrap(&message.text, width)
                    .into_iter()
                    .rev()
                    .map(move |line| (line, color))
            })
            .take(count)
            .collect();
        if !rows.is_empty() {
            let height = (rows.len() as f32 * 20.0 + 10.0) * s;
            let area = Rect {
                origin: input.origin - vec2(0.0, height + 5.0 * s),
                size: vec2(input.size.x, height),
            };
            self.gradient(
                area,
                5.0 * s,
                [0x2d261f, 0x171412],
                if open { 0.95 } else { 0.82 },
                0.02,
            );
            for (row, (line, color)) in rows.into_iter().rev().enumerate() {
                self.text(
                    line,
                    area.origin + vec2(10.0, 19.0 + 20.0 * row as f32) * s,
                    s,
                    color,
                );
            }
        }
        if open {
            let (alpha, offset) = (self.alpha, self.offset);
            self.enter(s);
            self.slot(input, s, true, false);
            let start = input.origin + vec2(10.0, 19.0) * s;
            self.text(">", start, s, BRASS);
            let start = start + vec2(18.0 * s, 0.0);
            self.input_text(
                &hud.chat.draft,
                start,
                s,
                input.size.x / s - 95.0,
                "Сообщение или /help",
            );
            self.text_keycap(
                "Enter",
                Rect {
                    origin: input.origin + vec2(input.size.x - 53.0 * s, 5.0 * s),
                    size: vec2(47.0, 18.0) * s,
                },
                s,
            );
            self.alpha = alpha;
            self.offset = offset;
        }
    }

    fn input_text(
        &mut self,
        input: &TextInput,
        start: Vec2,
        s: f32,
        width: f32,
        placeholder: &str,
    ) {
        let (left, right) = input.parts();
        let preedit = &input.preedit[..self.text_prefix(&input.preedit, width * 0.5)];
        let mut length = self.text_width(preedit);
        let mut begin = left.len();
        for (index, ch) in left.char_indices().rev() {
            length += self.art.glyph(ch).advance;
            if length > width {
                break;
            }
            begin = index;
        }
        let x = self.text(&left[begin..], start, s, INK);
        let x = self.text(preedit, vec2(x, start.y), s, BRASS);
        self.fill(
            Rect {
                origin: vec2(x, start.y - 12.0 * s),
                size: vec2(s.max(1.0), 15.0 * s),
            },
            0.0,
            INK,
        );
        let remaining = width - (x - start.x) / s - 2.0;
        self.text(
            &right[..self.text_prefix(right, remaining)],
            vec2(x + 2.0 * s, start.y),
            s,
            INK,
        );
        if left.is_empty() && right.is_empty() && preedit.is_empty() {
            self.text(placeholder, start + vec2(5.0 * s, 0.0), 0.93 * s, SECONDARY);
        }
    }

    fn mining_progress(&mut self, progress: f32) {
        let bar = Rect {
            origin: self.screen * 0.5 + vec2(-25.0, 17.0),
            size: vec2(50.0, 5.0),
        };
        self.fill(bar, 2.0, 0x29201a);
        let inner = bar.inset(1.0);
        self.fill(
            Rect {
                size: vec2(inner.size.x * progress, inner.size.y),
                ..inner
            },
            1.0,
            0xf4cd87,
        );
    }

    fn vitals(&mut self, vitals: Vitals, layout: &HudLayout) {
        let s = layout.hotbar_scale;
        let gap = 6.0 * s;
        let health = Rect {
            size: vec2((layout.vitals.size.x - gap) * 0.5, layout.vitals.size.y),
            ..layout.vitals
        };
        let hunger = Rect {
            origin: health.origin + vec2(health.size.x + gap, 0.0),
            ..health
        };
        self.vital(
            health,
            s,
            self.art.health,
            0xdc6c63,
            vitals.health(),
            MAX_HEALTH,
        );
        self.vital(
            hunger,
            s,
            self.art.hunger,
            0xd8a756,
            vitals.hunger(),
            MAX_HUNGER,
        );
    }

    fn vital(&mut self, rect: Rect, s: f32, label: Mask, color: u32, value: u8, max: u8) {
        self.gradient(rect, 5.0 * s, [0x7c6348, 0x4b3c31], 1.0, 0.04);
        self.gradient(rect.inset(s), 4.0 * s, [0x302820, 0x1c1917], 1.0, 0.04);
        self.label(label, rect.origin + vec2(8.0, 12.0) * s, s, INK);

        let end = rect.origin + vec2(rect.size.x - 11.0 * s, 12.0 * s);
        for (column, glyph) in format!("{value}/{max}").bytes().rev().enumerate() {
            let mask = if glyph == b'/' {
                self.art.slash
            } else {
                self.art.digits[usize::from(glyph - b'0')]
            };
            self.stamp(mask, end - vec2(8.0 * column as f32 * s, 0.0), s, INK);
        }

        let mut meter = Rect {
            origin: rect.origin + vec2(8.0, 24.0) * s,
            size: vec2(rect.size.x - 16.0 * s, 5.0 * s),
        };
        self.fill(meter, 2.0 * s, 0x130f0e);
        if value > 0 {
            meter.size.x *= f32::from(value) / f32::from(max);
            self.fill(meter, (2.0 * s).min(meter.size.x * 0.5), color);
        }
    }

    fn death(&mut self, hud: &Hud, layout: &HudLayout) {
        let panel = layout.death;
        let s = layout.death_scale;
        let shadow = Rect {
            origin: panel.origin + vec2(-3.0, 6.0) * s,
            size: panel.size + vec2(6.0, 0.0) * s,
        };
        self.gradient(shadow, 12.0 * s, [0x100908; 2], 0.75, 0.0);
        self.gradient(panel, 10.0 * s, [0x947250, 0x553b30], 1.0, 0.04);
        self.gradient(panel.inset(s), 9.0 * s, [0x352922, 0x201918], 1.0, 0.06);
        self.stamp(
            self.art.death,
            vec2(panel.center().x, panel.origin.y + 47.0 * s),
            s,
            INK,
        );
        for (action, label) in [
            (DeathAction::Respawn, self.art.respawn),
            (DeathAction::Exit, self.art.exit),
        ] {
            let button = layout.death_button(action);
            let hovered = hud.cursor.is_some_and(|cursor| button.contains(cursor));
            self.slot(button, s, matches!(action, DeathAction::Respawn), hovered);
            self.stamp(label, button.center(), s, INK);
        }
    }

    fn slot(&mut self, rect: Rect, scale: f32, active: bool, hovered: bool) {
        let (hover, select) = self.anim.widget(rect, hovered, active);
        let rim = mix(
            mix([0x6c5947, 0x4b4035], [0xd6b179, 0x93714a], select),
            mix([0x9d8059, 0x6a5441], [0xf0c890, 0xae8758], select),
            hover,
        );
        let well = mix(
            mix([0x1b1816, 0x2b241e], [0x51402d, 0x342a20], select),
            mix([0x28211b, 0x342920], [0x665139, 0x483624], select),
            hover,
        );
        self.gradient(rect, 4.0 * scale, rim, 1.0, 0.05);
        self.gradient(rect.inset(scale), 3.0 * scale, well, 1.0, 0.09);
    }

    fn keycap(&mut self, label: Mask, rect: Rect, scale: f32) {
        self.fill(rect, 3.0 * scale, 0x685540);
        self.fill(rect.inset(scale), 2.0 * scale, 0x332b24);
        self.stamp(label, rect.center(), scale, INK);
    }

    fn text_keycap(&mut self, text: &str, rect: Rect, scale: f32) {
        self.fill(rect, 3.0 * scale, 0x685540);
        self.fill(rect.inset(scale), 2.0 * scale, 0x332b24);
        let width = self.text_width(text).max(1.0);
        let fit = (0.72 * scale).min((rect.size.x - 6.0 * scale) / width);
        self.centered_text(text, rect.center(), fit, INK);
    }

    fn text(&mut self, text: &str, baseline: Vec2, scale: f32, color: u32) -> f32 {
        self.text_opacity(text, baseline, scale, color, 1.0)
    }

    fn text_opacity(
        &mut self,
        text: &str,
        baseline: Vec2,
        scale: f32,
        color: u32,
        opacity: f32,
    ) -> f32 {
        let mut position = baseline;
        for ch in text.chars() {
            let glyph = self.art.glyph(ch);
            if let Some(mask) = glyph.mask {
                self.mask(
                    Rect {
                        origin: position + glyph.offset * scale,
                        size: mask.size * scale,
                    },
                    mask,
                    color,
                    opacity,
                );
            }
            position.x += glyph.advance * scale;
        }
        position.x
    }

    fn centered_text(&mut self, text: &str, center: Vec2, scale: f32, color: u32) {
        let origin = center + vec2(-self.text_width(text) * 0.5, 5.0) * scale;
        self.text(text, origin, scale, color);
    }

    fn text_width(&self, text: &str) -> f32 {
        text.chars().map(|ch| self.art.glyph(ch).advance).sum()
    }

    fn text_prefix(&self, text: &str, max: f32) -> usize {
        let mut width = 0.0;
        for (index, ch) in text.char_indices() {
            width += self.art.glyph(ch).advance;
            if width > max {
                return index;
            }
        }
        text.len()
    }

    fn wrap<'a>(&self, mut text: &'a str, width: f32) -> Vec<&'a str> {
        let mut lines = Vec::new();
        while !text.is_empty() {
            let mut end = self.text_prefix(text, width);
            if end < text.len()
                && let Some(space) = text[..end].rfind(' ')
                && space > 0
            {
                end = space;
            }
            if end == 0 {
                end = text.chars().next().expect("nonempty line").len_utf8();
            }
            let (line, rest) = text.split_at(end);
            lines.push(line);
            text = rest.trim_start_matches(' ');
        }
        lines
    }

    fn stamp(&mut self, mask: Mask, center: Vec2, scale: f32, color: u32) {
        self.label(
            mask,
            center - vec2(mask.size.x * scale * 0.5, 0.0),
            scale,
            color,
        );
    }

    fn label(&mut self, mask: Mask, at: Vec2, scale: f32, color: u32) {
        let size = mask.size * scale;
        self.mask(
            Rect {
                origin: at - vec2(0.0, size.y * 0.5),
                size,
            },
            mask,
            color,
            1.0,
        );
    }

    fn fill(&mut self, rect: Rect, corner: f32, color: u32) {
        self.gradient(rect, corner, [color; 2], 1.0, 0.0);
    }

    fn mask(&mut self, rect: Rect, mask: Mask, color: u32, opacity: f32) {
        self.quad(rect, mask, 0.0, [color; 2], opacity, 0.0);
    }

    fn gradient(&mut self, rect: Rect, corner: f32, colors: [u32; 2], opacity: f32, grain: f32) {
        self.quad(rect, self.art.white, corner, colors, opacity, grain);
    }

    fn quad(
        &mut self,
        rect: Rect,
        mask: Mask,
        corner: f32,
        colors: [u32; 2],
        opacity: f32,
        grain: f32,
    ) {
        let ndc = vec2(2.0, -2.0) / self.screen;
        let origin = (rect.origin + self.offset) * ndc + vec2(-1.0, 1.0);
        let span = rect.size * ndc;
        let [top, bottom] = colors.map(|rgb| rgba(rgb, opacity * self.alpha, self.srgb));
        self.quads.push(Quad {
            clip: [origin.x, origin.y, span.x, span.y],
            top,
            bottom,
            uv: mask.uv,
            shape: [rect.size.x, rect.size.y, corner, grain],
        });
    }
}

/// Blends two pairs of top/bottom gradient colors.
fn mix(from: [u32; 2], to: [u32; 2], t: f32) -> [u32; 2] {
    [
        mix_channel(from[0], to[0], t),
        mix_channel(from[1], to[1], t),
    ]
}

fn mix_channel(from: u32, to: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let from = ((from >> shift) & 0xff) as f32;
        let to = ((to >> shift) & 0xff) as f32;
        (from + (to - from) * t).round() as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

fn rgba(rgb: u32, opacity: f32, linear: bool) -> [f32; 4] {
    let [r, g, b] = [16, 8, 0].map(|shift| {
        let value = ((rgb >> shift) & 255) as f32 / 255.0;
        if !linear {
            value
        } else if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    });
    [r, g, b, opacity]
}
