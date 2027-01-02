//! One alarm at a moment in real time. Nothing runs while it waits.
//!
//! Windows compares it with the clock of the PC. So it follows when the clock is set, and when the
//! moment passes while the PC sleeps, it rings right after waking. It never wakes the PC.

use std::ffi::c_void;

use cd_core::clocks::Moment;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    CancelWaitableTimer, CloseThreadpoolWait, CreateThreadpoolWait, CreateWaitableTimerExW,
    PTP_CALLBACK_INSTANCE, PTP_WAIT, SetThreadpoolWait, SetWaitableTimer, TIMER_ALL_ACCESS,
    WaitForThreadpoolWaitCallbacks,
};
use windows::core::{PCWSTR, Result};

type Callback = Box<dyn Fn() + Send + Sync>;

/// Silent after it is dropped. Do not drop it from inside its own call: that would wait for itself.
pub struct Alarm {
    timer: HANDLE,
    wait: PTP_WAIT,
    rang: *mut Callback,
}

// Windows allows all of these calls from any thread.
unsafe impl Send for Alarm {}

impl Alarm {
    /// `rang` runs on a Windows thread and should return quickly. It can rarely come once too often
    /// when the alarm was set to another moment just as it rang.
    pub fn new(rang: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        unsafe {
            let timer = CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS.0)?;
            let rang: *mut Callback = Box::into_raw(Box::new(Box::new(rang)));
            match CreateThreadpoolWait(Some(ring), Some(rang.cast()), None) {
                Ok(wait) => Ok(Self { timer, wait, rang }),
                Err(error) => {
                    drop(Box::from_raw(rang));
                    let _ = CloseHandle(timer);
                    Err(error)
                }
            }
        }
    }

    /// Rings once, or at once for a moment in the past. Forgets the moment that was set before, and
    /// `None` sets no other.
    pub fn set(&self, when: Option<Moment>) -> Result<()> {
        unsafe {
            SetThreadpoolWait(self.wait, None, None);
            let Some(when) = when else { return CancelWaitableTimer(self.timer) };
            SetWaitableTimer(self.timer, &ticks(when), 0, None, None, false)?;
            SetThreadpoolWait(self.wait, Some(self.timer), None);
        }
        Ok(())
    }
}

impl Drop for Alarm {
    fn drop(&mut self) {
        unsafe {
            SetThreadpoolWait(self.wait, None, None);
            // After this, no call runs or is still on its way.
            WaitForThreadpoolWaitCallbacks(self.wait, true);
            CloseThreadpoolWait(self.wait);
            let _ = CloseHandle(self.timer);
            drop(Box::from_raw(self.rang));
        }
    }
}

/// Windows counts steps of 100 nanoseconds since 1601. Below zero would mean "from now".
fn ticks(when: Moment) -> i64 {
    const UNTIL_1970: u64 = 116_444_736_000_000_000;
    when.saturating_mul(10_000).saturating_add(UNTIL_1970).min(i64::MAX as u64) as i64
}

unsafe extern "system" fn ring(_: PTP_CALLBACK_INSTANCE, rang: *mut c_void, _: PTP_WAIT, _: u32) {
    unsafe { (*rang.cast::<Callback>())() };
}

#[cfg(test)]
mod tests {
    use super::*;
    use cd_core::clocks::now;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn rings_once_at_the_right_moment() {
        let (sender, rings) = channel();
        let alarm = Alarm::new(move || sender.send(now()).unwrap()).unwrap();
        let soon = Duration::from_secs(5);
        let due = now() + 300;
        alarm.set(Some(due)).unwrap();
        let rang = rings.recv_timeout(soon).unwrap();
        // The timer of Windows can be a few milliseconds ahead of its clock.
        assert!(rang + 20 >= due && rang < due + 3_000, "{due} {rang}");
        assert!(rings.recv_timeout(Duration::from_millis(300)).is_err(), "rang twice");

        alarm.set(Some(1)).unwrap();
        rings.recv_timeout(soon).expect("a moment in the past rings at once");
        alarm.set(Some(u64::MAX)).unwrap();
        alarm.set(Some(now() + 200)).unwrap();
        alarm.set(None).unwrap();
        assert!(rings.recv_timeout(Duration::from_millis(500)).is_err(), "was turned off");
        alarm.set(Some(now() + 200)).unwrap();
        drop(alarm);
        assert!(rings.recv_timeout(Duration::from_millis(500)).is_err(), "was dropped");
    }
}
