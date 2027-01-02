//! What the log says about this computer, so that a problem can be understood from the log alone.
//! Nothing personal goes in here: no window titles, songs, file names or user names.

use std::cell::RefCell;
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_SUCCESS, FILETIME};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::core::{PCWSTR, w};

use crate::{glass, monitor, studio};

thread_local! {
    static SEEN: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    static SCREENS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Reads from where Windows keeps its own version. The official functions pretend to be older.
fn read_version(name: PCWSTR, kind: REG_ROUTINE_FLAGS, value: &mut [u16]) -> bool {
    let mut size = size_of_val(value) as u32;
    let key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let value = value.as_mut_ptr().cast();
    unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, key, name, kind, None, Some(value), Some(&mut size)) == ERROR_SUCCESS
    }
}

fn windows_version() -> String {
    let text = |name| {
        let mut value = [0u16; 64];
        read_version(name, RRF_RT_REG_SZ, &mut value);
        String::from_utf16_lossy(value.split(|unit| *unit == 0).next().unwrap_or_default())
    };
    let mut patch = [0u16; 2];
    read_version(w!("UBR"), RRF_RT_REG_DWORD, &mut patch);
    let patch = u32::from(patch[0]) | u32::from(patch[1]) << 16;
    format!("{} build {}.{patch}", text(w!("DisplayVersion")), text(w!("CurrentBuildNumber")))
}

fn graphics_cards() -> windows::core::Result<Vec<String>> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }?;
    let cards = (0..).map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok());
    Ok(cards
        .filter_map(|card| unsafe { card.GetDesc1() }.ok())
        .map(|about| {
            let name = String::from_utf16_lossy(&about.Description);
            let software = studio::is_software(&about);
            format!("{}{}", name.trim_end_matches('\0'), if software { " (software)" } else { "" })
        })
        .collect())
}

fn time(time: FILETIME) -> Duration {
    let steps = u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    Duration::from_micros(steps / 10)
}

/// How long this program has been running, and how much of that the processor was busy with it.
fn running() -> (Duration, Duration) {
    let [mut start, mut end, mut system, mut own] = [FILETIME::default(); 4];
    unsafe {
        let _ = GetProcessTimes(GetCurrentProcess(), &mut start, &mut end, &mut system, &mut own);
        (time(GetSystemTimeAsFileTime()).saturating_sub(time(start)), time(system) + time(own))
    }
}

/// Call whenever something is shown. Only the first time is written down.
pub fn visible(name: &'static str) {
    SEEN.with_borrow_mut(|seen| {
        if !seen.contains(&name) {
            seen.push(name);
            log::info!("{name} visible {} ms after the start", running().0.as_millis());
        }
    });
}

pub fn start_up() {
    log::info!("Windows {}", windows_version());
    match graphics_cards() {
        Ok(cards) => log::info!("graphics cards: {}", cards.join(", ")),
        Err(error) => log::warn!("could not list the graphics cards: {error}"),
    }
    if let Some(studio) = studio::existing() {
        log::info!("drawing with: {}", studio.adapter().0);
        let glass::Conditions { transparency, energy_saver, .. } = glass::conditions(&studio);
        let word = |on| if on { "on" } else { "off" };
        log::info!("transparency effects {}, energy saver {}", word(transparency), word(energy_saver));
        log::info!("animation effects of Windows {}", word(studio::moves()));
    }
    screens();
}

/// Writes down the screens if they changed.
pub fn screens() {
    let now = monitor::describe_all();
    SCREENS.with_borrow_mut(|known| {
        if *known != now {
            log::info!("{} screens", now.len());
            now.iter().for_each(|screen| log::info!("  {screen}"));
            *known = now;
        }
    });
}

pub fn usage() {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let place = (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>();
    if let Err(error) = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), place, size) } {
        log::warn!("could not read the memory use: {error}");
    }
    let (age, busy) = running();
    log::info!(
        "after {} s: {:.1} MB memory of our own, {:.1} MB with shared parts, {} ms of processor time",
        age.as_secs(),
        memory.PrivateUsage as f64 / 1_048_576.0,
        memory.WorkingSetSize as f64 / 1_048_576.0,
        busy.as_millis(),
    );
}
