//! Windows' own "Do not disturb". Only newer versions of Windows 11 let programs see it.

use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    ToastNotificationManager, ToastNotificationManagerForUser, ToastNotificationMode,
};
use windows::core::Result;

/// Keeps watching until dropped.
pub struct Quiet {
    manager: ToastNotificationManagerForUser,
    token: i64,
}

impl Quiet {
    /// `changed` runs once right now, and then on a background thread after every change. Fails if
    /// this version of Windows does not tell.
    pub fn watch(changed: impl Fn(bool) + Send + 'static) -> Result<Self> {
        let is_on = |manager: &ToastNotificationManagerForUser| {
            manager.NotificationMode().map(|mode| mode != ToastNotificationMode::Unrestricted)
        };
        let manager = ToastNotificationManager::GetDefault()?;
        changed(is_on(&manager)?);
        let handler = TypedEventHandler::new(
            move |manager: windows::core::Ref<ToastNotificationManagerForUser>, _| {
                changed(is_on(manager.ok()?)?);
                Ok(())
            },
        );
        let token = manager.NotificationModeChanged(&handler)?;
        Ok(Self { manager, token })
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        let _ = self.manager.RemoveNotificationModeChanged(self.token);
    }
}
