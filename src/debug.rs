use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use glam::Vec3;
use winit::window::Window;

#[cfg(target_os = "linux")]
#[path = "debug/linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "debug/windows.rs"]
mod platform;

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    pub fn cpu_name() -> Option<String> {
        None
    }

    pub struct Counters;

    impl Counters {
        pub fn new(_: &wgpu::AdapterInfo) -> Option<Self> {
            None
        }

        pub fn read(&mut self) -> (Option<f64>, Option<f64>) {
            (None, None)
        }
    }
}

const GAME_VERSION: &str = "dev-version";
const REFRESH_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Hardware {
    cpu_name: Option<String>,
    cpu_usage: Option<f64>,
    gpu_usage: Option<f64>,
}

pub struct DebugHud {
    hardware: Arc<Mutex<Hardware>>,
    _stop: mpsc::Sender<()>,
    fps_since: Instant,
    frames: u32,
    fps: Option<u32>,
}

impl DebugHud {
    pub fn new(adapter: wgpu::AdapterInfo, window: &Arc<Window>) -> Self {
        let hardware = Arc::new(Mutex::new(Hardware::default()));
        let sample = Arc::clone(&hardware);
        let window = Arc::downgrade(window);
        let (stop, stopped) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("hardware-monitor".into())
            .spawn(move || {
                sample.lock().unwrap().cpu_name = platform::cpu_name();
                let mut counters = platform::Counters::new(&adapter);
                loop {
                    let (cpu, gpu) = counters
                        .as_mut()
                        .map_or((None, None), platform::Counters::read);
                    {
                        let mut hardware = sample.lock().unwrap();
                        hardware.cpu_usage = cpu;
                        hardware.gpu_usage = gpu;
                    }
                    if let Some(window) = window.upgrade() {
                        window.request_redraw();
                    } else {
                        break;
                    }
                    if stopped.recv_timeout(REFRESH_INTERVAL)
                        != Err(mpsc::RecvTimeoutError::Timeout)
                        || counters.is_none()
                    {
                        break;
                    }
                }
            });

        Self {
            hardware,
            _stop: stop,
            fps_since: Instant::now(),
            frames: 0,
            fps: None,
        }
    }

    pub fn reset_fps(&mut self) {
        self.fps_since = Instant::now();
        self.frames = 0;
        self.fps = None;
    }

    pub fn frame_presented(&mut self) {
        self.frames += 1;
        let now = Instant::now();
        let elapsed = now - self.fps_since;
        if elapsed >= REFRESH_INTERVAL {
            self.fps = Some((f64::from(self.frames) / elapsed.as_secs_f64()).round() as u32);
            self.fps_since = now;
            self.frames = 0;
        }
    }

    pub fn text(&self, backend: &str, gpu_name: &str, position: Vec3, playing: bool) -> String {
        let fps = if playing {
            self.fps.map_or_else(|| "--".into(), |fps| fps.to_string())
        } else {
            "0 (paused)".into()
        };
        let hardware = self.hardware.lock().unwrap();
        let cpu_name = hardware.cpu_name.as_deref().unwrap_or("N/A");
        let cpu = usage(hardware.cpu_usage);
        let gpu = usage(hardware.gpu_usage);
        format!(
            "Rustorium {GAME_VERSION}\nFPS: {fps}   Renderer: {backend}\n\
             XYZ: {:.2} / {:.2} / {:.2}\nCPU: {cpu:>4} {cpu_name}\nGPU: {gpu:>4} {gpu_name}",
            position.x, position.y, position.z,
        )
    }
}

fn usage(percent: Option<f64>) -> String {
    percent.map_or_else(|| "N/A".into(), |percent| format!("{percent:.0}%"))
}
