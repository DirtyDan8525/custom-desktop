//! Everything that can play sound, and choosing one of them.

use cd_core::lists::Speaker;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eCommunications, eConsole,
    eMultimedia, eRender,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantToStringAlloc, PropVariantToUInt32};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::{GUID, HSTRING, PCWSTR, PWSTR, Result};

use crate::volume::when_any_speakers_change;
use crate::worker::Worker;

enum Job {
    Read,
    Choose(String),
}

/// Keeps watching until dropped. Sleeps until Windows says that something changed.
pub struct Speakers(Worker<Job>);

impl Speakers {
    /// `changed` runs on a background thread: once at the start, after every change, and after
    /// every `choose`, even one that failed.
    pub fn watch(changed: impl Fn(Vec<Speaker>) + Send + 'static) -> std::io::Result<Self> {
        Worker::start("speakers", move |jobs, inbox| {
            let devices: IMMDeviceEnumerator =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
            let events = when_any_speakers_change(move || jobs.send(Job::Read));
            unsafe { devices.RegisterEndpointNotificationCallback(&events) }?;
            let mut shown = read(&devices).unwrap_or_default();
            changed(shown.clone());
            while let Some(batch) = inbox.wait() {
                let mut answer = false;
                for job in batch {
                    let Job::Choose(id) = job else { continue };
                    answer = true;
                    if let Err(error) = choose(&id) {
                        log::warn!("could not choose other speakers: {error}");
                    }
                }
                let now = read(&devices).unwrap_or_default();
                if answer || now != shown {
                    shown = now;
                    changed(shown.clone());
                }
            }
            let _ = unsafe { devices.UnregisterEndpointNotificationCallback(&events) };
            Ok(())
        })
        .map(Self)
    }

    /// For everything, calls included, like the sound settings of Windows.
    pub fn choose(&self, id: &str) {
        self.0.send(Job::Choose(id.into()));
    }
}

fn read(devices: &IMMDeviceEnumerator) -> Result<Vec<Speaker>> {
    let mut all = Vec::new();
    unsafe {
        let chosen = devices.GetDefaultAudioEndpoint(eRender, eMultimedia).and_then(|one| id(&one)).ok();
        let found = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for index in 0..found.GetCount()? {
            // It can be unplugged right now.
            if let Ok(mut speaker) = found.Item(index).and_then(|one| about(&one)) {
                speaker.chosen = chosen.as_ref() == Some(&speaker.id);
                all.push(speaker);
            }
        }
    }
    all.sort_by_cached_key(|speaker| speaker.name.0.to_lowercase());
    Ok(all)
}

/// Windows leaves giving back the text to us.
unsafe fn take(text: PWSTR) -> String {
    unsafe {
        let copy = text.to_hstring().to_string_lossy();
        CoTaskMemFree(Some(text.0.cast()));
        copy
    }
}

unsafe fn id(device: &IMMDevice) -> Result<String> {
    unsafe { Ok(take(device.GetId()?)) }
}

unsafe fn about(device: &IMMDevice) -> Result<Speaker> {
    const NAME: PROPERTYKEY =
        PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
    const FORM: PROPERTYKEY =
        PROPERTYKEY { fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e), pid: 0 };
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ)?;
        let name = take(PropVariantToStringAlloc(&store.GetValue(&NAME)?)?);
        let form = store.GetValue(&FORM).and_then(|value| PropVariantToUInt32(&value));
        let kind = match form {
            Ok(3 | 5) => "headphones",
            Ok(9) => "screen",
            _ => "speaker",
        };
        Ok(Speaker { id: id(device)?, name: name.as_str().into(), kind, chosen: false })
    }
}

/// Windows' own sound settings use this. Microsoft does not describe it, but it has been the same
/// since Windows 7.
#[allow(dead_code)]
mod policy {
    use windows::Win32::Media::Audio::ERole;
    use windows::core::{IUnknown, PCWSTR, Result, interface_decl};

    interface_decl! {
        unsafe trait IPolicyConfig(IPolicyConfig_Vtbl, IPolicyConfig_Impl) : IUnknown
            = 0xf8679f50_850a_41cf_9c72_430f290290c8
        {
            // Ten functions we do not use. They keep the last one in its place.
            unsafe fn slot_0(&self) -> Result<()>;
            unsafe fn slot_1(&self) -> Result<()>;
            unsafe fn slot_2(&self) -> Result<()>;
            unsafe fn slot_3(&self) -> Result<()>;
            unsafe fn slot_4(&self) -> Result<()>;
            unsafe fn slot_5(&self) -> Result<()>;
            unsafe fn slot_6(&self) -> Result<()>;
            unsafe fn slot_7(&self) -> Result<()>;
            unsafe fn slot_8(&self) -> Result<()>;
            unsafe fn slot_9(&self) -> Result<()>;
            unsafe fn set_default_endpoint(&self, device: PCWSTR, role: ERole) -> Result<()>;
        }
    }
}

fn choose(id: &str) -> Result<()> {
    const POLICY: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    let id = HSTRING::from(id);
    unsafe {
        let policy: policy::IPolicyConfig = CoCreateInstance(&POLICY, None, CLSCTX_ALL)?;
        for role in [eConsole, eMultimedia, eCommunications] {
            policy.set_default_endpoint(PCWSTR(id.as_ptr()), role)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    /// Also has to work on a computer without speakers, such as the build machine.
    #[test]
    fn answers_even_if_the_speakers_do_not_exist() {
        let (sender, news) = channel();
        let speakers = Speakers::watch(move |all| {
            let _ = sender.send(all);
        })
        .unwrap();
        let first = news.recv_timeout(Duration::from_secs(20)).unwrap();
        speakers.choose("{0.0.0.00000000}.{00000000-0000-0000-0000-000000000000}");
        assert_eq!(news.recv_timeout(Duration::from_secs(20)).unwrap(), first);
    }
}
