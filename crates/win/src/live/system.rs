//! How busy the processor, the graphics card and the memory are. Uses only what Windows gives to
//! every program, so there is no temperature of the processor: that takes a driver.

use std::time::Duration;

use cd_core::live::Update;
use cd_core::live::system::{CpuTimes, Gpu, Reading, busiest_gpu};
use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_ADAPTER_PERFDATA, D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYADAPTERINFO,
    D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo, KMTQAITYPE_ADAPTERPERFDATA,
};
use windows::Win32::Foundation::{FILETIME, LUID};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::w;

use super::Changed;
use crate::worker::Worker;

/// The first reading comes quickly. It is the average since the start.
const FIRST: Duration = Duration::from_millis(500);
const EVERY: Duration = Duration::from_secs(2);

pub fn start(changed: Changed) -> std::io::Result<Worker<()>> {
    Worker::start("system load", move |_jobs, inbox| {
        let gpus = Gpus::open();
        if gpus.is_none() {
            log::info!("Windows does not say how busy the graphics card is");
        }
        let mut before = cpu_times();
        let mut shown = None;
        let mut pause = FIRST;
        while inbox.wait_for(pause).is_some() {
            pause = EVERY;
            let now = cpu_times();
            let gpu = gpus.as_ref().and_then(Gpus::busiest);
            let reading = Reading {
                cpu: now.zip(before).and_then(|(now, before)| now.usage_since(before)),
                gpu: gpu.map(|gpu| gpu.usage),
                gpu_temp: gpu.and_then(temperature),
                memory: memory(),
            };
            before = now;
            let reading = reading.rounded();
            if shown != Some(reading) {
                shown = Some(reading);
                changed(Update::System(reading));
            }
        }
        Ok(())
    })
}

fn cpu_times() -> Option<CpuTimes> {
    let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let ticks = |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    // Windows counts doing nothing as kernel time.
    Some(CpuTimes { idle: ticks(idle), total: ticks(kernel) + ticks(user) })
}

fn memory() -> Option<f64> {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    let total = status.ullTotalPhys;
    (total > 0).then(|| total.saturating_sub(status.ullAvailPhys) as f64 / total as f64)
}

/// The counters that Task Manager also shows.
struct Gpus {
    query: PDH_HQUERY,
    engines: PDH_HCOUNTER,
}

impl Gpus {
    fn open() -> Option<Self> {
        let mut gpus = Self { query: PDH_HQUERY::default(), engines: PDH_HCOUNTER::default() };
        unsafe {
            if PdhOpenQueryW(None, 0, &mut gpus.query) != 0 {
                return None;
            }
            let path = w!(r"\GPU Engine(*)\Utilization Percentage");
            let added = PdhAddEnglishCounterW(gpus.query, path, 0, &mut gpus.engines);
            // The counters need a moment to compare with.
            (added == 0).then(|| PdhCollectQueryData(gpus.query))?;
        }
        Some(gpus)
    }

    fn busiest(&self) -> Option<Gpu> {
        // The names are stored behind the items, in the same piece of memory.
        let mut items: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> = Vec::new();
        let (mut bytes, mut count) = (0, 0);
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let read = |bytes: &mut u32, count: &mut u32, items| {
                PdhGetFormattedCounterArrayW(self.engines, PDH_FMT_DOUBLE, bytes, count, items)
            };
            if read(&mut bytes, &mut count, None) != PDH_MORE_DATA {
                return None;
            }
            items.reserve((bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()));
            if read(&mut bytes, &mut count, Some(items.as_mut_ptr())) != 0 {
                return None;
            }
            items.set_len(count as usize);
        }
        // An engine without a valid value has just come or gone.
        let valid = items.iter().filter(|item| item.FmtValue.CStatus <= 1);
        let engines: Vec<(String, f64)> = valid
            .filter_map(|item| unsafe {
                Some((item.szName.to_string().ok()?, item.FmtValue.Anonymous.doubleValue))
            })
            .collect();
        busiest_gpu(engines.iter().map(|(name, percent)| (name.as_str(), *percent)))
    }
}

impl Drop for Gpus {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// In Celsius, if the driver of the card tells Windows.
fn temperature(gpu: Gpu) -> Option<f64> {
    let (high, low) = gpu.luid;
    let mut card =
        D3DKMT_OPENADAPTERFROMLUID { AdapterLuid: LUID { LowPart: low, HighPart: high as i32 }, hAdapter: 0 };
    let mut data = D3DKMT_ADAPTER_PERFDATA::default();
    let answer = unsafe {
        D3DKMTOpenAdapterFromLuid(&mut card).ok().ok()?;
        let mut question = D3DKMT_QUERYADAPTERINFO {
            hAdapter: card.hAdapter,
            Type: KMTQAITYPE_ADAPTERPERFDATA,
            pPrivateDriverData: (&raw mut data).cast(),
            PrivateDriverDataSize: size_of_val(&data) as u32,
        };
        let answer = D3DKMTQueryAdapterInfo(&mut question);
        let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: card.hAdapter });
        answer
    };
    // In tenths of a degree, and 0 if the driver does not know.
    (answer.is_ok() && data.Temperature > 0).then(|| f64::from(data.Temperature) / 10.0)
}
