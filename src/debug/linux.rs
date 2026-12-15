use std::{fs, path::PathBuf};

pub fn cpu_name() -> Option<String> {
    let cpuinfo = fs::read_to_string("/proc/cpuinfo").ok()?;
    cpuinfo.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        let value = value.trim();
        (key.trim() == "model name" && !value.is_empty()).then(|| value.to_owned())
    })
}

pub struct Counters {
    cpu_previous: Option<(u64, u64)>,
    gpu: Option<PathBuf>,
}

impl Counters {
    pub fn new(adapter: &wgpu::AdapterInfo) -> Option<Self> {
        Some(Self {
            cpu_previous: None,
            gpu: gpu_counter(adapter),
        })
    }

    pub fn read(&mut self) -> (Option<f64>, Option<f64>) {
        let cpu = cpu_times().and_then(|(idle, total)| {
            let (old_idle, old_total) = self.cpu_previous.replace((idle, total))?;
            let idle = idle.saturating_sub(old_idle);
            let total = total.checked_sub(old_total)?;
            (total != 0).then(|| total.saturating_sub(idle) as f64 * 100.0 / total as f64)
        });
        let gpu = self
            .gpu
            .as_ref()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|value| value.trim().parse::<f64>().ok())
            .filter(|percent| (0.0..=100.0).contains(percent));
        (cpu, gpu)
    }
}

fn cpu_times() -> Option<(u64, u64)> {
    let stat = fs::read_to_string("/proc/stat").ok()?;
    let mut fields = stat.lines().next()?.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    // Guest time is already included in user and nice time.
    let mut times = [0_u64; 8];
    for (time, field) in times.iter_mut().zip(fields) {
        *time = field.parse().ok()?;
    }
    Some((times[3] + times[4], times.iter().sum()))
}

fn gpu_counter(adapter: &wgpu::AdapterInfo) -> Option<PathBuf> {
    if adapter.vendor == 0 || adapter.device_type == wgpu::DeviceType::Cpu {
        return None;
    }
    let mut matches = fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .filter_map(|card| {
            let name = card.file_name();
            let index = name.to_str()?.strip_prefix("card")?;
            index.parse::<u32>().ok()?;
            let device = card.path().join("device");
            let pci_id = |field| {
                let value = fs::read_to_string(device.join(field)).ok()?;
                u32::from_str_radix(value.trim().strip_prefix("0x")?, 16).ok()
            };
            (pci_id("vendor")? == adapter.vendor
                && (adapter.device == 0 || pci_id("device")? == adapter.device))
                .then(|| device.join("gpu_busy_percent"))
        });
    let counter = matches.next()?;
    (matches.next().is_none() && counter.exists()).then_some(counter)
}
