//! The Wi-Fi networks around us, and joining those Windows already knows. Passwords are never
//! handled here: for a new network, Windows shows its own list.

use std::ffi::c_void;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use cd_core::lists::{Attempt, Network, Networks, Trying, merge};
use cd_core::private::Private;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE, HMODULE, WIN32_ERROR};
use windows::Win32::NetworkManagement::WiFi::{
    L2_NOTIFICATION_DATA, WLAN_AVAILABLE_NETWORK, WLAN_AVAILABLE_NETWORK_CONNECTED,
    WLAN_AVAILABLE_NETWORK_HAS_PROFILE, WLAN_AVAILABLE_NETWORK_LIST, WLAN_CONNECTION_PARAMETERS,
    WLAN_INTERFACE_INFO_LIST, WLAN_NOTIFICATION_CALLBACK, WLAN_NOTIFICATION_SOURCE_ACM,
    WLAN_NOTIFICATION_SOURCES, dot11_BSS_type_infrastructure, wlan_connection_mode_profile,
    wlan_notification_acm_connection_attempt_fail,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{BOOL, GUID, HSTRING, PCSTR, PCWSTR, Result, s, w};

use crate::worker::{Jobs, Worker};

const PATIENCE: Duration = Duration::from_secs(25);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Around {
    pub networks: Networks,
    /// By the name of the network.
    pub attempt: Option<Attempt<Private>>,
}

enum Job {
    Read,
    /// The last attempt did not work.
    Failed,
    Join {
        name: Private,
        profile: Private,
    },
    Leave,
}

/// Keeps watching until dropped. Only needed while the list is open.
pub struct Wifi(Worker<Job>);

impl Wifi {
    /// Also starts looking for networks. `changed` runs on a background thread: once soon, and
    /// after every change.
    pub fn watch(changed: impl Fn(Around) + Send + 'static) -> std::io::Result<Self> {
        Worker::start("wifi", move |jobs, inbox| {
            let client = Client::open()?;
            let _events = Events::listen(&client, jobs);
            client.scan();
            let mut trying: Trying<Private> = Trying::default();
            let mut shown = None;
            loop {
                let networks = client.networks();
                let on = |name: &Private| match &networks {
                    Networks::Found(all) => all.iter().any(|one| one.connected && one.name == *name),
                    // Leaving is all that can be done then.
                    _ => false,
                };
                trying.check(Instant::now(), on);
                let now = Around { networks, attempt: trying.attempt().cloned() };
                if shown.as_ref() != Some(&now) {
                    shown = Some(now.clone());
                    changed(now.clone());
                }
                let batch = match trying.until() {
                    Some(at) => inbox.wait_for(at.saturating_duration_since(Instant::now())),
                    None => inbox.wait(),
                };
                let Some(batch) = batch else { return Ok(()) };
                for job in batch {
                    let result = match job {
                        Job::Read => continue,
                        Job::Failed => {
                            trying.fail();
                            continue;
                        }
                        Job::Join { name, profile } => {
                            trying.begin(Instant::now(), name, true, PATIENCE);
                            client.join(&profile)
                        }
                        Job::Leave => {
                            if let Networks::Found(all) = &now.networks
                                && let Some(current) = all.iter().find(|network| network.connected)
                            {
                                trying.begin(Instant::now(), current.name.clone(), false, PATIENCE);
                            }
                            client.leave()
                        }
                    };
                    if let Err(error) = result {
                        log::warn!("could not change the Wi-Fi network: {error}");
                        trying.fail();
                    }
                }
            }
        })
        .map(Self)
    }

    /// Only for a network that Windows already knows.
    pub fn join(&self, name: &Private, profile: &Private) {
        self.0.send(Job::Join { name: name.clone(), profile: profile.clone() });
    }

    pub fn leave(&self) {
        self.0.send(Job::Leave);
    }
}

type Open = unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32;
type Close = unsafe extern "system" fn(HANDLE, *const c_void) -> u32;
type Interfaces = unsafe extern "system" fn(HANDLE, *const c_void, *mut *mut WLAN_INTERFACE_INFO_LIST) -> u32;
type List = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    u32,
    *const c_void,
    *mut *mut WLAN_AVAILABLE_NETWORK_LIST,
) -> u32;
type Free = unsafe extern "system" fn(*const c_void);
type Scan =
    unsafe extern "system" fn(HANDLE, *const GUID, *const c_void, *const c_void, *const c_void) -> u32;
type Connect =
    unsafe extern "system" fn(HANDLE, *const GUID, *const WLAN_CONNECTION_PARAMETERS, *const c_void) -> u32;
type Disconnect = unsafe extern "system" fn(HANDLE, *const GUID, *const c_void) -> u32;
type Notify = unsafe extern "system" fn(
    HANDLE,
    WLAN_NOTIFICATION_SOURCES,
    BOOL,
    WLAN_NOTIFICATION_CALLBACK,
    *const c_void,
    *const c_void,
    *mut u32,
) -> u32;

/// Loaded when needed, because not every kind of Windows has Wi-Fi, and our program would not even
/// start there.
struct Functions {
    close: Close,
    interfaces: Interfaces,
    list: List,
    free: Free,
    scan: Scan,
    connect: Connect,
    disconnect: Disconnect,
    notify: Notify,
}

/// `F` has to be the type of that function.
unsafe fn function<F: Copy>(library: HMODULE, name: PCSTR) -> Result<F> {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    let found = unsafe { GetProcAddress(library, name) }.ok_or_else(windows::core::Error::from_thread)?;
    Ok(unsafe { std::mem::transmute_copy(&found) })
}

fn check(code: u32) -> Result<()> {
    WIN32_ERROR(code).ok()
}

struct Client {
    handle: HANDLE,
    /// The first Wi-Fi adapter, like in the quick settings of Windows.
    adapter: GUID,
    call: Functions,
}

impl Client {
    fn open() -> Result<Self> {
        unsafe {
            let library = LoadLibraryExW(w!("wlanapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
            let open: Open = function(library, s!("WlanOpenHandle"))?;
            let call = Functions {
                close: function(library, s!("WlanCloseHandle"))?,
                interfaces: function(library, s!("WlanEnumInterfaces"))?,
                list: function(library, s!("WlanGetAvailableNetworkList"))?,
                free: function(library, s!("WlanFreeMemory"))?,
                scan: function(library, s!("WlanScan"))?,
                connect: function(library, s!("WlanConnect"))?,
                disconnect: function(library, s!("WlanDisconnect"))?,
                notify: function(library, s!("WlanRegisterNotification"))?,
            };
            let mut handle = HANDLE::default();
            check(open(2, std::ptr::null(), &mut 0, &mut handle))?;
            let mut client = Self { handle, adapter: GUID::zeroed(), call };
            let mut list = std::ptr::null_mut();
            check((client.call.interfaces)(handle, std::ptr::null(), &mut list))?;
            if let Some(found) = list.as_ref()
                && found.dwNumberOfItems > 0
            {
                client.adapter = found.InterfaceInfo[0].InterfaceGuid;
            }
            (client.call.free)(list.cast());
            Ok(client)
        }
    }

    /// Windows tells us when it is done.
    fn scan(&self) {
        let none = std::ptr::null();
        if let Err(error) = check(unsafe { (self.call.scan)(self.handle, &self.adapter, none, none, none) }) {
            log::info!("could not look for networks, showing those Windows knows about: {error}");
        }
    }

    fn networks(&self) -> Networks {
        let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
        let code = unsafe { (self.call.list)(self.handle, &self.adapter, 0, std::ptr::null(), &mut list) };
        if code == ERROR_ACCESS_DENIED.0 {
            return Networks::NotAllowed;
        }
        if let Err(error) = check(code) {
            log::warn!("could not list the networks: {error}");
            return Networks::Found(Vec::new());
        }
        let seen: &[WLAN_AVAILABLE_NETWORK] = unsafe {
            let Some(found) = list.as_ref() else { return Networks::Found(Vec::new()) };
            // The list goes on after the one entry that Rust knows about.
            std::slice::from_raw_parts((&raw const (*list).Network).cast(), found.dwNumberOfItems as usize)
        };
        let seen = seen.iter().filter(|one| one.dot11BssType == dot11_BSS_type_infrastructure).map(|one| {
            let length = (one.dot11Ssid.uSSIDLength as usize).min(one.dot11Ssid.ucSSID.len());
            let name = String::from_utf8_lossy(&one.dot11Ssid.ucSSID[..length]).into_owned();
            let known = one.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0;
            let end = one.strProfileName.iter().position(|unit| *unit == 0);
            let profile = &one.strProfileName[..end.unwrap_or(one.strProfileName.len())];
            Network {
                name: Private(name),
                strength: one.wlanSignalQuality.min(100) as u8,
                locked: one.bSecurityEnabled.as_bool(),
                connected: one.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                profile: known.then(|| Private(String::from_utf16_lossy(profile))),
            }
        });
        let found = merge(seen);
        unsafe { (self.call.free)(list.cast()) };
        Networks::Found(found)
    }

    fn join(&self, profile: &Private) -> Result<()> {
        let profile = HSTRING::from(profile.0.as_str());
        let how = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(profile.as_ptr()),
            dot11BssType: dot11_BSS_type_infrastructure,
            ..Default::default()
        };
        check(unsafe { (self.call.connect)(self.handle, &self.adapter, &how, std::ptr::null()) })
    }

    fn leave(&self) -> Result<()> {
        check(unsafe { (self.call.disconnect)(self.handle, &self.adapter, std::ptr::null()) })
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // This also waits for the last event to be over.
        unsafe { (self.call.close)(self.handle, std::ptr::null()) };
    }
}

/// Who wants to know. Windows only takes a plain function.
static LISTENER: Mutex<Option<Jobs<Job>>> = Mutex::new(None);

struct Events;

impl Events {
    fn listen(client: &Client, jobs: Jobs<Job>) -> Self {
        *LISTENER.lock().unwrap_or_else(PoisonError::into_inner) = Some(jobs);
        let none = std::ptr::null();
        let result = unsafe {
            let notify = client.call.notify;
            let from = WLAN_NOTIFICATION_SOURCE_ACM;
            notify(client.handle, from, true.into(), Some(happened), none, none, std::ptr::null_mut())
        };
        if let Err(error) = check(result) {
            log::warn!("will not notice changes of the Wi-Fi: {error}");
        }
        Self
    }
}

unsafe extern "system" fn happened(news: *mut L2_NOTIFICATION_DATA, _: *mut c_void) {
    let Some(news) = (unsafe { news.as_ref() }) else { return };
    let failed = news.NotificationCode == wlan_notification_acm_connection_attempt_fail.0 as u32;
    if let Some(jobs) = &*LISTENER.lock().unwrap_or_else(PoisonError::into_inner) {
        jobs.send(if failed { Job::Failed } else { Job::Read });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The build machine has no Wi-Fi, and maybe not even the part of Windows for it. Only reads:
    /// a test must never disconnect somebody.
    #[test]
    fn a_computer_without_wifi_is_fine() {
        match Client::open() {
            Ok(client) => println!("networks: {:?}", client.networks()),
            Err(error) => println!("no Wi-Fi here: {error}"),
        }
        drop(Wifi::watch(|_| {}).unwrap());
    }
}
