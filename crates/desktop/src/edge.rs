//! A line one pixel high along the bottom of the screen that notices the mouse. It is only there
//! while the dock is tucked away, and goes as soon as the mouse touches it, so a click there still
//! reaches what is behind it.

use std::cell::Cell;

use cd_core::screen::Edges;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, HWND_TOPMOST, MA_NOACTIVATE,
    RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, WM_LBUTTONDOWN,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::dock;

const CLASS: PCWSTR = w!("CustomDesktop.Edge");

thread_local! {
    /// Where the mouse was when the line came back. Windows then reports it once more, although it
    /// did not move.
    static MOUSE: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
}

pub struct Edge(HWND);

impl Drop for Edge {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

fn mouse() -> (i32, i32) {
    let mut mouse = POINT::default();
    let _ = unsafe { GetCursorPos(&mut mouse) };
    (mouse.x, mouse.y)
}

impl Edge {
    pub fn new(module: HINSTANCE) -> Result<Self> {
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: module,
                lpszClassName: CLASS,
                ..Default::default()
            };
            // Fails harmlessly the second time.
            RegisterClassW(&class);
            // Without a picture of its own it cannot be seen, but the mouse still finds it.
            let extra = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
            let name = w!("Dock edge");
            CreateWindowExW(extra, CLASS, name, WS_POPUP, 0, 0, 0, 0, None, None, Some(module), None)
                .map(Self)
        }
    }

    pub fn show(&self, [left, _, right, bottom]: Edges) {
        MOUSE.set(mouse());
        let (top, flags) = (Some(HWND_TOPMOST), SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = unsafe { SetWindowPos(self.0, top, left, bottom - 1, right - left, 1, flags) };
    }

    pub fn hide(&self) {
        let _ = unsafe { ShowWindow(self.0, SW_HIDE) };
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE | WM_LBUTTONDOWN => {
            if message == WM_LBUTTONDOWN || mouse() != MOUSE.get() {
                dock::edge_touched();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
