//! Measures this PC for real. On its own, so that the processor time is only ours.
#![cfg(windows)]

use std::io::Write;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use cd_core::live::{Source, Update};
use cd_win::live::Live;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

/// Also shown when the test succeeds.
fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "live data: {text}");
}

fn processor_time() -> Duration {
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut start, &mut end, &mut kernel, &mut user) }.unwrap();
    let ticks = |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}

#[test]
fn measures_only_while_needed() {
    let (sender, updates) = channel();
    let mut live = Live::new(move |update| {
        let _ = sender.send(update);
    });
    assert!(updates.recv_timeout(Duration::from_millis(200)).is_err(), "nobody asked for anything yet");

    let before = processor_time();
    live.want(Source::ALL);
    let (mut system, mut batteries, mut sound) = (vec![], None, None);
    let start = Instant::now();
    let mut started = None;
    while let Some(left) = Duration::from_secs(20).checked_sub(start.elapsed()) {
        match updates.recv_timeout(left) {
            Ok(Update::System(reading)) => {
                system.push(reading);
                started.get_or_insert_with(|| (processor_time(), start.elapsed()));
            }
            Ok(Update::Batteries(found)) => batteries = Some(found.len()),
            Ok(Update::Sound(levels)) => sound = Some(levels.len()),
            Err(_) => break,
        }
    }
    let (ready, after) = started.expect("no reading of the PC");
    let (starting, running) = (ready - before, processor_time() - ready);
    say(&format!("{batteries:?} batteries, {sound:?} bars"));
    say(&format!(
        "processor time: {starting:?} to start, {running:?} in the {:?} after",
        start.elapsed() - after
    ));
    system.iter().for_each(|reading| say(&format!("{reading:?}")));

    let first = system[0];
    assert!(first.cpu.is_some_and(|part| (0.0..=1.0).contains(&part)));
    assert!(first.memory.is_some_and(|part| part > 0.0 && part < 1.0));
    assert!(batteries.is_some(), "no list of batteries");

    // One more may be on its way. After that it has to be quiet.
    live.want([]);
    std::thread::sleep(Duration::from_millis(500));
    while updates.try_recv().is_ok() {}
    assert!(updates.recv_timeout(Duration::from_secs(5)).is_err(), "still measuring");
}
