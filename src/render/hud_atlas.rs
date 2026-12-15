use std::{collections::HashMap, slice};

use anyhow::{Result, anyhow};
use fontdue::{
    Font, FontSettings,
    layout::{CoordinateSystem, Layout, LayoutSettings, TextStyle},
};
use glam::{Vec2, vec2};

use crate::hud::EQUIPMENT_ROWS;

pub const ATLAS_SIZE: usize = 1024;
const RASTER_SCALE: f32 = 2.0;
const TEXT_SIZE: f32 = 16.0;

const HELMET: &[&[[f32; 2]]] = &[
    &[
        [4.0, 12.0],
        [5.0, 8.0],
        [8.0, 5.0],
        [12.0, 3.5],
        [16.0, 5.0],
        [19.0, 8.0],
        [20.0, 12.0],
        [18.0, 20.0],
        [14.0, 20.0],
        [13.0, 16.0],
        [11.0, 16.0],
        [10.0, 20.0],
        [6.0, 20.0],
        [4.0, 12.0],
    ],
    &[[7.0, 11.0], [10.0, 11.0]],
    &[[14.0, 11.0], [17.0, 11.0]],
];
const CHEST: &[&[[f32; 2]]] = &[
    &[
        [8.0, 4.0],
        [12.0, 6.5],
        [16.0, 4.0],
        [21.0, 7.0],
        [19.0, 12.0],
        [17.0, 10.5],
        [17.0, 20.0],
        [7.0, 20.0],
        [7.0, 10.5],
        [5.0, 12.0],
        [3.0, 7.0],
        [8.0, 4.0],
    ],
    &[[9.0, 12.0], [12.0, 14.0], [15.0, 12.0]],
];
const LEGS: &[&[[f32; 2]]] = &[
    &[
        [6.0, 4.0],
        [18.0, 4.0],
        [18.0, 11.0],
        [20.0, 20.0],
        [14.0, 20.0],
        [12.0, 12.5],
        [10.0, 20.0],
        [4.0, 20.0],
        [6.0, 11.0],
        [6.0, 4.0],
    ],
    &[[6.0, 8.0], [18.0, 8.0]],
];
const BOOTS: &[&[[f32; 2]]] = &[
    &[
        [11.0, 4.0],
        [18.5, 4.0],
        [18.5, 20.0],
        [5.0, 20.0],
        [4.0, 17.0],
        [7.0, 14.0],
        [10.0, 14.0],
        [11.0, 10.0],
        [11.0, 4.0],
    ],
    &[[11.0, 8.0], [18.5, 8.0]],
];
const TRASH: &[&[[f32; 2]]] = &[
    &[[5.0, 7.0], [19.0, 7.0]],
    &[[9.0, 7.0], [9.0, 4.0], [15.0, 4.0], [15.0, 7.0]],
    &[[6.5, 7.0], [8.0, 20.0], [16.0, 20.0], [17.5, 7.0]],
    &[[10.5, 10.0], [11.0, 16.5]],
    &[[13.5, 10.0], [13.0, 16.5]],
];
const PICKAXE_HANDLE: &[&[[f32; 2]]] = &[&[[9.0, 21.0], [16.0, 7.5]]];
const PICKAXE_HEAD: &[&[[f32; 2]]] = &[&[
    [4.0, 9.0],
    [7.0, 6.0],
    [12.0, 4.5],
    [18.0, 5.5],
    [21.0, 8.0],
]];
#[derive(Clone, Copy)]
pub struct Mask {
    pub uv: [f32; 4],
    pub size: Vec2,
}

#[derive(Clone, Copy)]
pub struct Glyph {
    pub advance: f32,
    pub offset: Vec2,
    pub mask: Option<Mask>,
}

pub struct HudArt {
    pub white: Mask,
    pub glow: Mask,
    pub title: Mask,
    pub equipment: Mask,
    pub backpack: Mask,
    pub drag: Mask,
    pub mouse_key: Mask,
    pub close: Mask,
    pub armor_icons: [Mask; EQUIPMENT_ROWS],
    pub trash: Mask,
    pub pickaxe_handle: Mask,
    pub pickaxe_head: Mask,
    pub digits: [Mask; 10],
    pub slash: Mask,
    pub health: Mask,
    pub hunger: Mask,
    pub death: Mask,
    pub respawn: Mask,
    pub exit: Mask,
    pub cube: [Mask; 3],
    glyphs: HashMap<char, Glyph>,
}

impl HudArt {
    pub fn bake() -> Result<(Self, Vec<u8>)> {
        let serif = load_font(include_bytes!("../../assets/fonts/PTSerif-Regular.ttf"))?;
        let mono = load_font(include_bytes!("../../assets/fonts/SpaceMono-Regular.ttf"))?;
        let mut atlas = Atlas::new();
        let art = Self {
            white: atlas.insert(1, 1, &[255]),
            glow: atlas.glow(),
            title: atlas.text(&serif, "Инвентарь", 31.0),
            equipment: atlas.text(&serif, "Экипировка", 18.0),
            backpack: atlas.text(&serif, "Рюкзак", 18.0),
            drag: atlas.text(&serif, "Вращать модель", 14.0),
            mouse_key: atlas.text(&serif, "ЛКМ", 12.0),
            close: atlas.text(&serif, "Закрыть", 14.0),
            armor_icons: [HELMET, CHEST, LEGS, BOOTS].map(|paths| atlas.icon(paths)),
            trash: atlas.icon(TRASH),
            pickaxe_handle: atlas.icon(PICKAXE_HANDLE),
            pickaxe_head: atlas.icon(PICKAXE_HEAD),
            digits: ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"]
                .map(|digit| atlas.text(&mono, digit, 12.0)),
            slash: atlas.text(&mono, "/", 12.0),
            health: atlas.text(&serif, "Здоровье", 14.0),
            hunger: atlas.text(&serif, "Голод", 14.0),
            death: atlas.text(&serif, "Вы погибли.", 36.0),
            respawn: atlas.text(&serif, "Возродиться", 18.0),
            exit: atlas.text(&serif, "Выйти из игры", 18.0),
            cube: atlas.cube(),
            glyphs: atlas.glyphs(&serif),
        };
        Ok((art, atlas.pixels))
    }

    pub fn glyph(&self, ch: char) -> Glyph {
        self.glyphs
            .get(&ch)
            .copied()
            .unwrap_or_else(|| self.glyphs[&'?'])
    }
}

fn load_font(bytes: &'static [u8]) -> Result<Font> {
    Font::from_bytes(bytes, FontSettings::default())
        .map_err(|error| anyhow!("load HUD font: {error}"))
}

struct Atlas {
    pixels: Vec<u8>,
    x: usize,
    y: usize,
    row_height: usize,
}

impl Atlas {
    fn new() -> Self {
        Self {
            pixels: vec![0; ATLAS_SIZE * ATLAS_SIZE],
            x: 1,
            y: 1,
            row_height: 0,
        }
    }

    fn insert(&mut self, width: usize, height: usize, pixels: &[u8]) -> Mask {
        // Leave transparent texels between masks for linear filtering.
        if self.x + width >= ATLAS_SIZE {
            self.x = 1;
            self.y += self.row_height + 2;
            self.row_height = 0;
        }
        assert!(
            width + 2 <= ATLAS_SIZE && self.y + height < ATLAS_SIZE,
            "HUD atlas full"
        );
        for (row, data) in pixels.chunks_exact(width).enumerate() {
            let start = (self.y + row) * ATLAS_SIZE + self.x;
            self.pixels[start..start + width].copy_from_slice(data);
        }
        let texels = vec2(width as f32, height as f32);
        let origin = vec2(self.x as f32, self.y as f32);
        self.x += width + 2;
        self.row_height = self.row_height.max(height);
        let uv_origin = (origin + 0.5) / ATLAS_SIZE as f32;
        let uv_span = (texels - 1.0) / ATLAS_SIZE as f32;
        Mask {
            uv: [uv_origin.x, uv_origin.y, uv_span.x, uv_span.y],
            size: texels / RASTER_SCALE,
        }
    }

    fn text(&mut self, font: &Font, text: &str, size: f32) -> Mask {
        let mut layout = Layout::new(CoordinateSystem::PositiveYDown);
        layout.reset(&LayoutSettings::default());
        layout.append(
            slice::from_ref(font),
            &TextStyle::new(text, size * RASTER_SCALE, 0),
        );

        let glyphs = layout
            .glyphs()
            .iter()
            .filter(|glyph| glyph.width != 0 && glyph.height != 0);
        let left = glyphs
            .clone()
            .map(|glyph| glyph.x as i32)
            .min()
            .unwrap_or(0)
            - 1;
        let top = glyphs
            .clone()
            .map(|glyph| glyph.y as i32)
            .min()
            .unwrap_or(0)
            - 1;
        let right = glyphs
            .clone()
            .map(|glyph| glyph.x as i32 + glyph.width as i32)
            .max()
            .unwrap_or(0)
            + 1;
        let bottom = glyphs
            .clone()
            .map(|glyph| glyph.y as i32 + glyph.height as i32)
            .max()
            .unwrap_or(0)
            + 1;
        let (width, height) = ((right - left) as usize, (bottom - top) as usize);
        let mut pixels = vec![0u8; width * height];
        for glyph in glyphs {
            let (_, bitmap) = font.rasterize_config(glyph.key);
            let x = (glyph.x as i32 - left) as usize;
            let y = (glyph.y as i32 - top) as usize;
            for (row, alpha) in bitmap.chunks_exact(glyph.width).enumerate() {
                let start = (y + row) * width + x;
                for (pixel, &alpha) in pixels[start..start + glyph.width].iter_mut().zip(alpha) {
                    *pixel = (*pixel).max(alpha);
                }
            }
        }
        self.insert(width, height, &pixels)
    }

    fn glow(&mut self) -> Mask {
        const SIDE: usize = 64;
        let mut pixels = [0; SIDE * SIDE];
        for (index, alpha) in pixels.iter_mut().enumerate() {
            let point = (vec2((index % SIDE) as f32, (index / SIDE) as f32) + 0.5)
                * (2.0 / SIDE as f32)
                - 1.0;
            *alpha = ((1.0 - point.length_squared()).max(0.0).powi(3) * 255.0) as u8;
        }
        self.insert(SIDE, SIDE, &pixels)
    }

    fn glyphs(&mut self, font: &Font) -> HashMap<char, Glyph> {
        let mut characters: Vec<char> = font.chars().keys().copied().collect();
        characters.sort_unstable();
        characters
            .into_iter()
            .map(|ch| {
                let (metrics, pixels) = font.rasterize(ch, TEXT_SIZE * RASTER_SCALE);
                let mask = (metrics.width > 0 && metrics.height > 0)
                    .then(|| self.insert(metrics.width, metrics.height, &pixels));
                let offset = vec2(
                    metrics.xmin as f32,
                    -metrics.ymin as f32 - metrics.height as f32,
                ) / RASTER_SCALE;
                (
                    ch,
                    Glyph {
                        advance: metrics.advance_width / RASTER_SCALE,
                        offset,
                        mask,
                    },
                )
            })
            .collect()
    }

    fn cube(&mut self) -> [Mask; 3] {
        const SIDE: usize = 48;
        let top = vec2(12.0, 1.5);
        let center = vec2(12.0, 12.5);
        let bottom = vec2(12.0, 23.0);
        let left = vec2(1.5, 7.0);
        let right = vec2(22.5, 7.0);
        let lower_left = vec2(left.x, 17.5);
        let lower_right = vec2(right.x, 17.5);
        [
            [top, right, center, left],
            [left, center, bottom, lower_left],
            [center, right, lower_right, bottom],
        ]
        .map(|corners| {
            let mut pixels = [0; SIDE * SIDE];
            for (index, alpha) in pixels.iter_mut().enumerate() {
                let point =
                    (vec2((index % SIDE) as f32, (index / SIDE) as f32) + 0.5) / RASTER_SCALE;
                let distance = (0..4)
                    .map(|edge| {
                        let a = corners[edge];
                        let b = corners[(edge + 1) % 4];
                        (b - a).normalize().perp_dot(point - a)
                    })
                    .fold(f32::INFINITY, f32::min);
                let texture = 0.83 + 0.17 * ((index / 2 * 131 % 37) as f32 / 36.0);
                *alpha = ((distance * RASTER_SCALE + 0.5).clamp(0.0, 1.0) * texture * 255.0) as u8;
            }
            self.insert(SIDE, SIDE, &pixels)
        })
    }

    fn icon(&mut self, paths: &[&[[f32; 2]]]) -> Mask {
        const SIDE: usize = 48;
        let mut pixels = [0; SIDE * SIDE];
        for segment in paths.iter().flat_map(|path| path.windows(2)) {
            let start = Vec2::from_array(segment[0]);
            let direction = Vec2::from_array(segment[1]) - start;
            for (index, alpha) in pixels.iter_mut().enumerate() {
                let point =
                    (vec2((index % SIDE) as f32, (index / SIDE) as f32) + 0.5) / RASTER_SCALE;
                let delta = point - start;
                let along = (delta.dot(direction) / direction.length_squared()).clamp(0.0, 1.0);
                let distance = (delta - direction * along).length();
                let coverage = ((1.0 - distance) * RASTER_SCALE).clamp(0.0, 1.0);
                *alpha = (*alpha).max((coverage * 255.0) as u8);
            }
        }
        self.insert(SIDE, SIDE, &pixels)
    }
}
