//! Makes sure only one copy of something runs at a time.

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::PCWSTR;

/// Held for as long as this copy runs. Windows releases it even if the app is killed.
pub struct Instance(HANDLE);

impl Instance {
    /// `None` means another copy already holds this name.
    pub fn claim(name: PCWSTR) -> Option<Self> {
        let handle = unsafe { CreateMutexW(None, false, name) }.ok()?;
        // CreateMutexW also succeeds for a second copy, and only says so through the last error.
        let taken = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let instance = Self(handle);
        (!taken).then_some(instance)
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;

    #[test]
    fn only_one_at_a_time() {
        let name = w!("Local\\CustomDesktop.Test.Instance");
        let first = Instance::claim(name);
        assert!(first.is_some());
        assert!(Instance::claim(name).is_none());
        drop(first);
        assert!(Instance::claim(name).is_some());
    }
}
