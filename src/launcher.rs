use std::{num::NonZeroU32, sync::Arc};

use anyhow::{Result, anyhow};
use fontdue::{Font, FontSettings};
use winit::{
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, OwnedDisplayHandle},
    keyboard::{KeyCode, PhysicalKey},
    window::Window,
};

use crate::render::Backend;

const WIDTH: u32 = 504;
const HEIGHT: u32 = 344;
const BACKENDS: [Backend; 2] = [Backend::Vulkan, Backend::OpenGl];
const ROWS: [Rect; 2] = [Rect::new(28, 130, 448, 62), Rect::new(28, 204, 448, 62)];

const BACKGROUND: u32 = 0x15282b;
const TEXT: u32 = 0xf1f5de;
const MUTED: u32 = 0xa5beb1;
const LIME: u32 = 0xb8e681;

pub enum Choice {
    Continue,
    Exit,
    Select(Backend),
}

pub struct Launcher {
    surface: softbuffer::Surface<OwnedDisplayHandle, Arc<Window>>,
    pub window: Arc<Window>,
    font: Font,
    cursor: Option<PhysicalPosition<f64>>,
    active: usize,
    failed: Option<Backend>,
}

impl Launcher {
    pub fn new(event_loop: &ActiveEventLoop) -> Result<Self> {
        let window = Arc::new(
            event_loop.create_window(
                Window::default_attributes()
                    .with_title("Rustorium — Renderer")
                    .with_inner_size(LogicalSize::new(WIDTH, HEIGHT))
                    .with_resizable(false),
            )?,
        );
        let context = softbuffer::Context::new(event_loop.owned_display_handle())
            .map_err(|err| anyhow!("create renderer picker: {err}"))?;
        let surface = softbuffer::Surface::new(&context, window.clone())
            .map_err(|err| anyhow!("create renderer picker surface: {err}"))?;
        let font = Font::from_bytes(
            include_bytes!("../assets/fonts/SpaceMono-Regular.ttf").as_slice(),
            FontSettings::default(),
        )
        .map_err(|err| anyhow!("load renderer picker font: {err}"))?;
        window.request_redraw();
        Ok(Self {
            surface,
            window,
            font,
            cursor: None,
            active: 0,
            failed: None,
        })
    }

    pub fn show_failure(&mut self, backend: Backend) {
        self.failed = Some(backend);
        self.window.request_redraw();
    }

    pub fn event(&mut self, event: WindowEvent) -> Result<Choice> {
        match event {
            WindowEvent::CloseRequested => return Ok(Choice::Exit),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.window.request_redraw();
            }
            WindowEvent::RedrawRequested => self.draw()?,
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some(position);
                if let Some(index) = self.hovered() {
                    self.select(index);
                }
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(index) = self.hovered() {
                    return Ok(Choice::Select(BACKENDS[index]));
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == ElementState::Pressed && !event.repeat => {
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::Escape) => return Ok(Choice::Exit),
                    PhysicalKey::Code(KeyCode::KeyV) => return Ok(Choice::Select(Backend::Vulkan)),
                    PhysicalKey::Code(KeyCode::KeyO) => return Ok(Choice::Select(Backend::OpenGl)),
                    PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) => {
                        return Ok(Choice::Select(BACKENDS[self.active]));
                    }
                    PhysicalKey::Code(KeyCode::ArrowUp) => self.select(0),
                    PhysicalKey::Code(KeyCode::ArrowDown) => self.select(1),
                    PhysicalKey::Code(KeyCode::Tab) => self.select(1 - self.active),
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(Choice::Continue)
    }

    fn select(&mut self, index: usize) {
        if self.active != index {
            self.active = index;
            self.window.request_redraw();
        }
    }

    fn hovered(&self) -> Option<usize> {
        let cursor = self.cursor?;
        let (scale, x, y) = layout(self.window.inner_size());
        if scale == 0.0 {
            return None;
        }
        let point = ((cursor.x - x) / scale, (cursor.y - y) / scale);
        ROWS.iter().position(|row| row.contains(point))
    }

    fn draw(&mut self) -> Result<()> {
        let size = self.window.inner_size();
        let (Some(width), Some(height)) =
            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return Ok(());
        };
        self.surface
            .resize(width, height)
            .map_err(|err| anyhow!("resize renderer picker: {err}"))?;
        let mut buffer = self
            .surface
            .buffer_mut()
            .map_err(|err| anyhow!("draw renderer picker: {err}"))?;
        buffer.fill(BACKGROUND);
        let mut canvas = Canvas {
            pixels: &mut buffer,
            size,
            layout: layout(size),
            font: &self.font,
        };

        canvas.text(28, 71, "RUSTORIUM", 42.0, TEXT);
        canvas.text(28, 103, "Choose a renderer", 18.0, MUTED);

        for (index, row) in ROWS.into_iter().enumerate() {
            let active = self.active == index;
            if active {
                canvas.rect(row, LIME);
            }
            canvas.rect(
                Rect::new(row.x + 2, row.y + 2, row.w - 4, row.h - 4),
                if active { 0x2d4840 } else { 0x22393a },
            );
            canvas.text(row.x + 20, row.y + 40, BACKENDS[index].name(), 24.0, TEXT);
            canvas.rect(Rect::new(row.x + 394, row.y + 15, 32, 32), 0x162a2c);
            canvas.text(
                row.x + 405,
                row.y + 37,
                ["V", "O"][index],
                18.0,
                if active { LIME } else { MUTED },
            );
        }

        if let Some(backend) = self.failed {
            canvas.text(
                28,
                313,
                &format!("{} unavailable", backend.name()),
                16.0,
                0xf0a78d,
            );
        } else {
            canvas.text(28, 313, "Enter  Select    Esc  Exit", 16.0, MUTED);
        }

        self.window.pre_present_notify();
        buffer
            .present()
            .map_err(|err| anyhow!("present renderer picker: {err}"))
    }
}

fn layout(size: PhysicalSize<u32>) -> (f64, f64, f64) {
    let (width, height) = (f64::from(size.width), f64::from(size.height));
    let scale = (width / f64::from(WIDTH)).min(height / f64::from(HEIGHT));
    (
        scale,
        (width - f64::from(WIDTH) * scale) * 0.5,
        (height - f64::from(HEIGHT) * scale) * 0.5,
    )
}

#[derive(Clone, Copy)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Rect {
    const fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    fn contains(self, (x, y): (f64, f64)) -> bool {
        (f64::from(self.x)..f64::from(self.x + self.w)).contains(&x)
            && (f64::from(self.y)..f64::from(self.y + self.h)).contains(&y)
    }
}

struct Canvas<'a> {
    pixels: &'a mut [u32],
    size: PhysicalSize<u32>,
    layout: (f64, f64, f64),
    font: &'a Font,
}

impl Canvas<'_> {
    fn rect(&mut self, rect: Rect, color: u32) {
        let (scale, x, y) = self.layout;
        let x0 = (x + f64::from(rect.x) * scale).round() as usize;
        let x1 = (x + f64::from(rect.x + rect.w) * scale).round() as usize;
        let y0 = (y + f64::from(rect.y) * scale).round() as usize;
        let y1 = (y + f64::from(rect.y + rect.h) * scale).round() as usize;
        let stride = self.size.width as usize;
        for row in y0..y1.min(self.size.height as usize) {
            let start = row * stride;
            self.pixels[start + x0.min(stride)..start + x1.min(stride)].fill(color);
        }
    }

    fn text(&mut self, x: u32, baseline: u32, text: &str, size: f32, color: u32) {
        let (scale, offset_x, offset_y) = self.layout;
        let mut pen = offset_x + f64::from(x) * scale;
        let baseline = (offset_y + f64::from(baseline) * scale).round() as i32;
        let [_, red, green, blue] = color.to_be_bytes();

        for ch in text.chars() {
            let (metrics, pixels) = self.font.rasterize(ch, size * scale as f32);
            let left = pen.round() as i32 + metrics.xmin;
            let top = baseline - metrics.ymin - metrics.height as i32;
            pen += f64::from(metrics.advance_width);

            for (index, alpha) in pixels.into_iter().enumerate() {
                let x = left + (index % metrics.width) as i32;
                let y = top + (index / metrics.width) as i32;
                if alpha == 0
                    || !(0..self.size.width as i32).contains(&x)
                    || !(0..self.size.height as i32).contains(&y)
                {
                    continue;
                }
                let pixel = &mut self.pixels[y as usize * self.size.width as usize + x as usize];
                let [_, background_red, background_green, background_blue] = pixel.to_be_bytes();
                let alpha = u16::from(alpha);
                let blend = |background: u8, foreground: u8| {
                    ((u16::from(background) * (255 - alpha) + u16::from(foreground) * alpha) / 255)
                        as u8
                };
                *pixel = u32::from_be_bytes([
                    0,
                    blend(background_red, red),
                    blend(background_green, green),
                    blend(background_blue, blue),
                ]);
            }
        }
    }
}
