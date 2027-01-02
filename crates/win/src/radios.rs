//! Wi-Fi and Bluetooth: whether they are on, which network we are on, and switching them.
//!
//! Needs no admin rights and no package. The network name is the name Windows gave the saved
//! network, which is normally the same as the Wi-Fi name. The functions that return the real
//! Wi-Fi name make Windows 11 ask for permission to see your location, so they are not used.

use cd_core::private::Private;
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Foundation::TypedEventHandler;
use windows::Networking::Connectivity::{
    NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler,
};
use windows::core::Result;

use crate::worker::{Jobs, Worker};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    On,
    Off,
    /// Turned off by a hardware switch or by Windows, so we cannot turn it on.
    Blocked,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Radios {
    /// `None` means this computer has no Wi-Fi.
    pub wifi: Option<Switch>,
    /// The Wi-Fi network we are connected to.
    pub network: Option<Private>,
    /// Whether the internet comes through a cable.
    pub cable: bool,
    /// `None` means this computer has no Bluetooth.
    pub bluetooth: Option<Switch>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Wifi,
    Bluetooth,
}

enum Job {
    Find,
    Read,
    Set(Kind, bool),
}

/// Keeps watching until dropped.
pub struct RadioWatch(Worker<Job>);

impl RadioWatch {
    /// `changed` runs on a background thread: once at the start, after every change, and after
    /// every `set`, even one that failed, so a switch on screen can jump back.
    pub fn start(changed: impl Fn(Radios) + Send + 'static) -> std::io::Result<Self> {
        Worker::start("radios", move |jobs, inbox| {
            let events = jobs.clone();
            let token = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(
                move |_| {
                    events.send(Job::Read);
                    Ok(())
                },
            ))?;

            let mut found = find(&jobs);
            let mut shown = read(&found);
            changed(shown.clone());
            while let Some(batch) = inbox.wait() {
                let mut answer = false;
                for job in batch {
                    match job {
                        Job::Read => {}
                        Job::Find => found = find(&jobs),
                        Job::Set(kind, on) => {
                            answer = true;
                            if let Err(error) = set(&found, kind, on) {
                                log::warn!("could not switch {kind:?}: {error}");
                            }
                        }
                    }
                }
                let next = read(&found);
                if answer || next != shown {
                    shown = next;
                    changed(shown.clone());
                }
            }
            let _ = NetworkInformation::RemoveNetworkStatusChanged(token);
            Ok(())
        })
        .map(Self)
    }

    pub fn set(&self, kind: Kind, on: bool) {
        self.0.send(Job::Set(kind, on));
    }

    /// Looks for radios again. Windows has no light event for plugging in a Bluetooth stick, so
    /// call this when the quick settings open.
    pub fn refresh(&self) {
        self.0.send(Job::Find);
    }
}

/// A radio and our subscription to it.
struct Found {
    radio: Radio,
    kind: Kind,
    token: Option<i64>,
}

impl Drop for Found {
    fn drop(&mut self) {
        if let Some(token) = self.token {
            let _ = self.radio.RemoveStateChanged(token);
        }
    }
}

fn find(jobs: &Jobs<Job>) -> Vec<Found> {
    let radios = match Radio::GetRadiosAsync().and_then(|answer| answer.join()) {
        Ok(radios) => radios,
        Err(error) => {
            log::warn!("could not list the radios: {error}");
            return Vec::new();
        }
    };
    let found = radios.into_iter().filter_map(|radio| {
        let kind = match radio.Kind().ok()? {
            RadioKind::WiFi => Kind::Wifi,
            RadioKind::Bluetooth => Kind::Bluetooth,
            _ => return None,
        };
        let events = jobs.clone();
        let handler = TypedEventHandler::new(move |_, _| {
            events.send(Job::Read);
            Ok(())
        });
        Some(Found { token: radio.StateChanged(&handler).ok(), radio, kind })
    });
    found.collect()
}

fn read(found: &[Found]) -> Radios {
    let state = |kind| {
        let states = found.iter().filter(|radio| radio.kind == kind);
        together(states.filter_map(|radio| match radio.radio.State().ok()? {
            RadioState::On => Some(Switch::On),
            RadioState::Off => Some(Switch::Off),
            RadioState::Disabled => Some(Switch::Blocked),
            _ => None,
        }))
    };
    let wifi = state(Kind::Wifi);
    let network = if wifi == Some(Switch::On) { network_name().ok().flatten() } else { None };
    Radios { wifi, network, cable: has_cable().unwrap_or(false), bluetooth: state(Kind::Bluetooth) }
}

/// A computer can have two of the same kind, such as a Bluetooth stick next to the built-in one.
fn together(states: impl Iterator<Item = Switch>) -> Option<Switch> {
    states.min_by_key(|state| match state {
        Switch::On => 0,
        Switch::Off => 1,
        Switch::Blocked => 2,
    })
}

fn network_name() -> Result<Option<Private>> {
    for profile in NetworkInformation::GetConnectionProfiles()? {
        if profile.IsWlanConnectionProfile()?
            && profile.GetNetworkConnectivityLevel()? != NetworkConnectivityLevel::None
        {
            return Ok(Some(Private(profile.ProfileName()?.to_string_lossy())));
        }
    }
    Ok(None)
}

fn has_cable() -> Result<bool> {
    const ETHERNET: u32 = 6;
    for profile in NetworkInformation::GetConnectionProfiles()? {
        if profile.GetNetworkConnectivityLevel()? != NetworkConnectivityLevel::None
            && profile.NetworkAdapter().and_then(|adapter| adapter.IanaInterfaceType()) == Ok(ETHERNET)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn set(found: &[Found], kind: Kind, on: bool) -> Result<()> {
    allowed(Radio::RequestAccessAsync()?.join()?)?;
    let state = if on { RadioState::On } else { RadioState::Off };
    for radio in found.iter().filter(|radio| radio.kind == kind) {
        allowed(radio.radio.SetStateAsync(state)?.join()?)?;
    }
    Ok(())
}

fn allowed(status: RadioAccessStatus) -> Result<()> {
    if status == RadioAccessStatus::Allowed {
        return Ok(());
    }
    Err(windows::Win32::Foundation::E_ACCESSDENIED.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn one_radio_that_is_on_counts_as_on() {
        assert_eq!(together([Switch::Off, Switch::On].into_iter()), Some(Switch::On));
        assert_eq!(together([Switch::Blocked, Switch::Off].into_iter()), Some(Switch::Off));
        assert_eq!(together([].into_iter()), None);
    }

    /// Only reads. A test must never switch off somebody's Wi-Fi.
    #[test]
    fn reports_once_at_the_start() {
        let (sender, first) = channel();
        let _watch = RadioWatch::start(move |radios| {
            let _ = sender.send(radios);
        })
        .unwrap();
        assert!(first.recv_timeout(Duration::from_secs(20)).is_ok());
    }
}
