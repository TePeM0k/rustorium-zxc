use std::{collections::HashMap, mem::MaybeUninit, slice};

use windows::{
    Win32::{
        Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1},
        System::{
            Performance::{
                PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE,
                PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA, PdhAddEnglishCounterW,
                PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
                PdhGetFormattedCounterValue, PdhOpenQueryW,
            },
            Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
        },
    },
    core::{PCWSTR, w},
};

pub fn cpu_name() -> Option<String> {
    let mut name = [0u16; 256];
    let mut size = size_of_val(&name) as u32;
    // The size is the capacity of the writable buffer in bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(name.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.0 != 0 {
        return None;
    }
    let name = utf16_name(&name);
    (!name.is_empty()).then_some(name)
}

pub struct Counters {
    query: isize,
    cpu: Option<isize>,
    gpu: Option<(isize, String)>,
    gpu_items: Vec<MaybeUninit<PDH_FMT_COUNTERVALUE_ITEM_W>>,
    primed: bool,
}

impl Counters {
    pub fn new(adapter: &wgpu::AdapterInfo) -> Option<Self> {
        let mut query = 0;
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let cpu = add_counter(
            query,
            w!("\\Processor Information(_Total)\\% Processor Time"),
        );
        let gpu = gpu_luid(adapter).and_then(|luid| {
            add_counter(query, w!("\\GPU Engine(*)\\Utilization Percentage"))
                .map(|counter| (counter, luid))
        });
        let counters = Self {
            query,
            cpu,
            gpu,
            gpu_items: Vec::new(),
            primed: false,
        };
        (counters.cpu.is_some() || counters.gpu.is_some()).then_some(counters)
    }

    pub fn read(&mut self) -> (Option<f64>, Option<f64>) {
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return (None, None);
        }
        if !std::mem::replace(&mut self.primed, true) {
            return (None, None);
        }
        let cpu = self.cpu.and_then(|counter| {
            let mut value = PDH_FMT_COUNTERVALUE::default();
            let status =
                unsafe { PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut value) };
            if status != 0 {
                return None;
            }
            usage(&value).map(|usage| usage.min(100.0))
        });
        let gpu = self.gpu.as_ref().and_then(|(counter, luid)| {
            let items = read_gpu_items(*counter, &mut self.gpu_items)?;
            gpu_usage(luid, items)
        });
        (cpu, gpu)
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

fn add_counter(query: isize, path: PCWSTR) -> Option<isize> {
    let mut counter = 0;
    (unsafe { PdhAddEnglishCounterW(query, path, 0, &mut counter) } == 0).then_some(counter)
}

fn usage(value: &PDH_FMT_COUNTERVALUE) -> Option<f64> {
    if !matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) {
        return None;
    }
    // Both formatting calls request PDH_FMT_DOUBLE.
    let percent = unsafe { value.Anonymous.doubleValue };
    percent.is_finite().then_some(percent.max(0.0))
}

fn read_gpu_items(
    counter: isize,
    buffer: &mut Vec<MaybeUninit<PDH_FMT_COUNTERVALUE_ITEM_W>>,
) -> Option<&[PDH_FMT_COUNTERVALUE_ITEM_W]> {
    let mut bytes = 0;
    let mut count = 0;
    let status = unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None)
    };
    if status != PDH_MORE_DATA || bytes == 0 {
        return None;
    }
    buffer.resize_with(
        (bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()),
        MaybeUninit::uninit,
    );
    // The item array and its UTF-16 names share this buffer. Use the item type for alignment.
    let status = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut bytes,
            &mut count,
            Some(buffer.as_mut_ptr().cast()),
        )
    };
    if status != 0 || count as usize > buffer.len() {
        return None;
    }
    // On success PDH initialized the first `count` entries and their name pointers.
    Some(unsafe { slice::from_raw_parts(buffer.as_ptr().cast(), count as usize) })
}

fn gpu_usage(luid: &str, items: &[PDH_FMT_COUNTERVALUE_ITEM_W]) -> Option<f64> {
    let mut engines = HashMap::new();
    for item in items {
        let Some(usage) = usage(&item.FmtValue) else {
            continue;
        };
        if item.szName.is_null() {
            continue;
        }
        // The name points into the live buffer returned by PDH.
        let Ok(name) = (unsafe { item.szName.to_string() }) else {
            continue;
        };
        let Some((_, suffix)) = name.split_once("_luid_") else {
            continue;
        };
        let Some((item_luid, engine)) = suffix.split_once("_phys_") else {
            continue;
        };
        let Some((engine, _)) = engine.split_once("_engtype_") else {
            continue;
        };
        if item_luid.eq_ignore_ascii_case(luid) {
            *engines.entry(engine.to_owned()).or_insert(0.0) += usage;
        }
    }
    // Sum processes sharing one engine and use the busiest engine's utilization.
    engines
        .into_values()
        .reduce(f64::max)
        .map(|usage| usage.min(100.0))
}

fn gpu_luid(adapter: &wgpu::AdapterInfo) -> Option<String> {
    if adapter.device_type == wgpu::DeviceType::Cpu {
        return None;
    }
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1().ok()? };
    let mut best = None;
    let mut best_score = 0;
    // OpenGL can append driver details after the model and report no PCI device ID.
    let model = adapter.name.split('/').next()?.trim();
    for index in 0.. {
        let Ok(candidate) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        let Ok(desc) = (unsafe { candidate.GetDesc1() }) else {
            continue;
        };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let same_name = model.eq_ignore_ascii_case(&utf16_name(&desc.Description));
        let same_vendor = adapter.vendor != 0 && desc.VendorId == adapter.vendor;
        let same_device = same_vendor && adapter.device != 0 && desc.DeviceId == adapter.device;
        let score = match (same_device, same_name) {
            (true, true) => 3,
            (true, false) | (false, true) => 2,
            (false, false) if same_vendor && adapter.device == 0 => 1,
            _ => continue,
        };
        if score > best_score {
            best = Some(desc.AdapterLuid);
            best_score = score;
        } else if score == best_score {
            best = None;
        }
    }
    let luid = best?;
    Some(format!(
        "0x{:08x}_0x{:08x}",
        luid.HighPart as u32, luid.LowPart
    ))
}

fn utf16_name(name: &[u16]) -> String {
    let end = name
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(name.len());
    String::from_utf16_lossy(&name[..end]).trim().to_owned()
}
