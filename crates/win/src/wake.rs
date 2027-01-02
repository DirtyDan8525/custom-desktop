//! Tells us when the PC wakes from sleep or the internet is back, so nothing has to keep checking.

use std::ffi::c_void;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::NotifyNetworkConnectivityHintChange;
use windows::Win32::Networking::WinSock::{
    NL_NETWORK_CONNECTIVITY_HINT, NetworkConnectivityLevelHintInternetAccess,
};
use windows::Win32::System::Power::{
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, PowerRegisterSuspendResumeNotification,
};
use windows::Win32::UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC};

type Callback = Box<dyn Fn() + Send + Sync>;

/// Calls `woke` from a Windows thread, for as long as the app runs. It should return quickly.
pub fn watch(woke: impl Fn() + Send + Sync + 'static) {
    // Kept until the app ends, because Windows can call at any moment.
    let callback: Callback = Box::new(woke);
    let callback: &'static Callback = Box::leak(Box::new(callback));
    let context = (&raw const *callback).cast::<c_void>();

    let subscribe = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(power_changed),
        Context: context.cast_mut(),
    }));
    let recipient = HANDLE((&raw mut *subscribe).cast());
    let mut registration = std::ptr::null_mut();
    let result = unsafe {
        PowerRegisterSuspendResumeNotification(DEVICE_NOTIFY_CALLBACK, recipient, &mut registration)
    };
    if let Err(error) = result.ok() {
        log::warn!("will not notice waking from sleep: {error}");
    }

    let mut registration = HANDLE::default();
    let result = unsafe {
        NotifyNetworkConnectivityHintChange(Some(network_changed), Some(context), 0, &mut registration)
    };
    if let Err(error) = result.ok() {
        log::warn!("will not notice the network coming back: {error}");
    }
}

unsafe extern "system" fn power_changed(context: *const c_void, event: u32, _: *const c_void) -> u32 {
    if event == PBT_APMRESUMEAUTOMATIC {
        unsafe { (*context.cast::<Callback>())() };
    }
    0
}

unsafe extern "system" fn network_changed(context: *const c_void, hint: NL_NETWORK_CONNECTIVITY_HINT) {
    if hint.ConnectivityLevel == NetworkConnectivityLevelHintInternetAccess {
        unsafe { (*context.cast::<Callback>())() };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn can_be_registered() {
        super::watch(|| {});
    }
}
