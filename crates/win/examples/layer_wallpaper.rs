//! Stands in for Wallpaper Engine: a red window behind the desktop icons. For `tests/layer.ps1`.
//!
//! Since Windows 11 24H2 it goes inside `Progman`, directly behind the icons, the way Microsoft
//! told wallpaper programs to. Before that it goes inside the `WorkerW` behind the icons. The
//! steps are the ones Lively Wallpaper (GPL-3.0) documents; the code is our own.

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::CreateSolidBrush;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{Error, w};

    unsafe extern "system" fn proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if message == WM_DESTROY {
            println!("the wallpaper was destroyed");
            unsafe { PostQuitMessage(0) };
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    unsafe {
        let shell = GetShellWindow();
        // Asks Explorer to split the desktop into icons and wallpaper.
        SendMessageTimeoutW(shell, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 2000, None);
        let raised = GetWindowLongPtrW(shell, GWL_EXSTYLE) as u32 & WS_EX_NOREDIRECTIONBITMAP.0 != 0;
        let (parent, icons) = if raised {
            (shell, Some(FindWindowExW(Some(shell), None, w!("SHELLDLL_DefView"), None)?))
        } else {
            let mut icons = FindWindowExW(None, None, w!("WorkerW"), None)?;
            while FindWindowExW(Some(icons), None, w!("SHELLDLL_DefView"), None).is_err() {
                icons = FindWindowExW(None, Some(icons), w!("WorkerW"), None)?;
            }
            (FindWindowExW(None, Some(icons), w!("WorkerW"), None)?, None)
        };

        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: w!("LayerTest.Wallpaper"),
            hbrBackground: CreateSolidBrush(COLORREF(0x0000FF)),
            ..Default::default()
        };
        RegisterClassW(&class);
        let mut place = RECT::default();
        GetClientRect(parent, &mut place)?;
        let name = w!("Wallpaper");
        let window = CreateWindowExW(
            WS_EX_NOACTIVATE,
            class.lpszClassName,
            name,
            WS_POPUP,
            0,
            0,
            place.right,
            place.bottom,
            None,
            None,
            None,
            None,
        )?;
        if raised {
            SetWindowLongPtrW(window, GWL_STYLE, WS_CHILD.0 as isize);
            SetWindowLongPtrW(window, GWL_EXSTYLE, (WS_EX_LAYERED | WS_EX_NOACTIVATE).0 as isize);
        }
        SetParent(window, Some(parent))?;
        if raised {
            SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA)?;
        }
        SetWindowPos(window, icons, 0, 0, place.right, place.bottom, SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
        if let Some(Ok(own)) = raised.then(|| FindWindowExW(Some(shell), None, w!("WorkerW"), None)) {
            SetWindowPos(own, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)?;
        }
        println!("attached, {} structure", if raised { "24H2" } else { "older" });

        let mut message = MSG::default();
        loop {
            match GetMessageW(&mut message, None, 0, 0).0 {
                0 => return Ok(()),
                -1 => return Err(Error::from_thread()),
                _ => DispatchMessageW(&message),
            };
        }
    }
}

#[cfg(not(windows))]
fn main() {}
