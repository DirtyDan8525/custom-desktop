//! Pretends to be a music player for 60 seconds, without any sound. Its first argument is the name of
//! the song. For `tests/smoke.ps1` and `tests/players.rs`.

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    use std::time::Duration;
    use windows::Foundation::TypedEventHandler;
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
        SystemMediaTransportControlsButton as Button, SystemMediaTransportControlsButtonPressedEventArgs,
        SystemMediaTransportControlsTimelineProperties,
    };
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, GetMessageW, MSG, SetTimer, WINDOW_EX_STYLE, WM_TIMER, WS_POPUP,
    };
    use windows::core::{HSTRING, factory, w};

    let title = std::env::args().nth(1).unwrap_or("A Test Song".into());
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let (class, name) = (w!("STATIC"), w!("Test player"));
        let style = WINDOW_EX_STYLE(0);
        let window = CreateWindowExW(style, class, name, WS_POPUP, 0, 0, 0, 0, None, None, None, None)?;
        let interop = factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        let controls: SystemMediaTransportControls = interop.GetForWindow(window)?;
        controls.SetIsEnabled(true)?;
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsNextEnabled(true)?;
        let own = controls.clone();
        controls.ButtonPressed(&TypedEventHandler::new(move |_, pressed: windows::core::Ref<_>| {
            let pressed: &SystemMediaTransportControlsButtonPressedEventArgs = pressed.ok()?;
            match pressed.Button()? {
                Button::Play => own.SetPlaybackStatus(MediaPlaybackStatus::Playing),
                Button::Pause => own.SetPlaybackStatus(MediaPlaybackStatus::Paused),
                _ => Ok(()),
            }
        }))?;

        let about = controls.DisplayUpdater()?;
        about.SetType(MediaPlaybackType::Music)?;
        about.MusicProperties()?.SetTitle(&HSTRING::from(title))?;
        about.MusicProperties()?.SetArtist(&HSTRING::from("Nobody in Particular"))?;
        about.Update()?;
        controls.SetPlaybackStatus(MediaPlaybackStatus::Playing)?;
        let place = SystemMediaTransportControlsTimelineProperties::new()?;
        place.SetEndTime(Duration::from_secs(200).try_into().unwrap_or_default())?;
        place.SetPosition(Duration::from_secs(80).try_into().unwrap_or_default())?;
        controls.UpdateTimelineProperties(&place)?;
        println!("playing");

        SetTimer(Some(window), 1, 60_000, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 && message.message != WM_TIMER {
            DispatchMessageW(&message);
        }
        controls.SetIsEnabled(false)
    }
}

#[cfg(not(windows))]
fn main() {}
