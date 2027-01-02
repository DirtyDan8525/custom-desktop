//! The notch features on a real desktop. These change the clipboard and move the mouse, so they
//! only run on the build machine.
#![cfg(windows)]

use std::cell::RefCell;
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use cd_core::clipboard::{Content, MARKERS, MAY_KEEP, Picture};
use cd_core::previews::{Place, Size};
use cd_win::alerts::Alerts;
use cd_win::clipboard::Clipboard;
use cd_win::previews::Previews;
use cd_win::shelf::{Drag, DropTarget, drag_out};
use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, GetDC, GetPixel, ReleaseDC};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput,
    VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, SW_MINIMIZE, SetCursorPos, ShowWindow, WINDOW_EX_STYLE, WM_LBUTTONDOWN, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE, WindowFromPoint,
};
use windows::core::{HSTRING, PCWSTR};

/// Also shown when the test succeeds.
fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "features: {text}");
}

fn on_build_machine() -> bool {
    std::env::var_os("GITHUB_ACTIONS").is_some()
}

/// Filled with one color, written as 0xBBGGRR.
fn window(color: u32, place: RECT, extra: WINDOW_EX_STYLE) -> HWND {
    unsafe {
        let name = HSTRING::from(format!("Features.{color:x}"));
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hbrBackground: CreateSolidBrush(COLORREF(color)),
            lpszClassName: PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&class);
        let (style, extra) = (WS_POPUP | WS_VISIBLE, WS_EX_TOPMOST | WS_EX_NOACTIVATE | extra);
        let (width, height) = (place.right - place.left, place.bottom - place.top);
        CreateWindowExW(
            extra, &name, &name, style, place.left, place.top, width, height, None, None, None, None,
        )
        .unwrap()
    }
}

unsafe extern "system" fn proc(
    window: HWND,
    message: u32,
    w: windows::Win32::Foundation::WPARAM,
    l: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    unsafe { DefWindowProcW(window, message, w, l) }
}

/// Handles messages until one is `stop` or the time is over.
fn pump(time: Duration, stop: Option<u32>) -> bool {
    let end = Instant::now() + time;
    let mut message = MSG::default();
    while Instant::now() < end {
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            if Some(message.message) == stop {
                return true;
            }
            unsafe { DispatchMessageW(&message) };
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

fn screen_color(x: i32, y: i32) -> u32 {
    unsafe {
        let screen = GetDC(None);
        let color = GetPixel(screen, x, y);
        ReleaseDC(None, screen);
        color.0
    }
}

#[test]
fn previews_of_other_windows() {
    if !on_build_machine() {
        return;
    }
    const RED: u32 = 0x0000ff;
    let source = window(RED, RECT { left: 600, top: 400, right: 800, bottom: 500 }, WINDOW_EX_STYLE(0));
    // The second kind has no surface of its own, like windows that are drawn with composition.
    for (color, extra) in [(0x202020, WINDOW_EX_STYLE(0)), (0x303030, WS_EX_NOREDIRECTIONBITMAP)] {
        let host = window(color, RECT { left: 100, top: 400, right: 400, bottom: 550 }, extra);
        let closed = window(0x404040, RECT { left: 0, top: 0, right: 9, bottom: 9 }, extra);
        unsafe { DestroyWindow(closed) }.unwrap();
        let previews = Previews::open(host, &[source, closed]);
        assert_eq!(previews.sizes(), [Size { width: 200, height: 100 }, Size::default()]);
        let place = Place { x: 20, y: 30, size: Size { width: 100, height: 50 } };
        previews.show(&[place], 1.0);
        pump(Duration::from_millis(800), None);
        let [inside, outside] = [screen_color(170, 455), screen_color(350, 455)];
        say(&format!("preview in a window of kind {:x}: {inside:06x}, next to it {outside:06x}", extra.0));
        assert_eq!(inside, RED);
        assert_ne!(outside, RED);
        // What has no place is hidden.
        previews.show(&[], 1.0);
        pump(Duration::from_millis(500), None);
        assert_ne!(screen_color(170, 455), RED);

        previews.show(&[place], 1.0);
        drop(previews);
        pump(Duration::from_millis(500), None);
        assert_ne!(screen_color(170, 455), RED);
        unsafe { DestroyWindow(host) }.unwrap();
    }

    let host = window(0x202020, RECT { left: 100, top: 400, right: 400, bottom: 550 }, WINDOW_EX_STYLE(0));
    let _ = unsafe { ShowWindow(source, SW_MINIMIZE) };
    pump(Duration::from_millis(500), None);
    let previews = Previews::open(host, &[source]);
    assert_eq!(previews.sizes(), [Size { width: 200, height: 100 }], "minimized");
    previews.show(&[Place { x: 20, y: 30, size: Size { width: 100, height: 50 } }], 1.0);
    pump(Duration::from_millis(800), None);
    say(&format!("preview of a minimized window: {:06x}", screen_color(170, 455)));
    for window in [host, source] {
        unsafe { DestroyWindow(window) }.unwrap();
    }
}

/// Copies like another program would.
fn copy(formats: &[(u32, &[u8])]) {
    unsafe {
        let start = Instant::now();
        while OpenClipboard(None).is_err() {
            assert!(start.elapsed() < Duration::from_secs(5), "the clipboard stays in use");
            std::thread::sleep(Duration::from_millis(10));
        }
        EmptyClipboard().unwrap();
        for (format, bytes) in formats {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), GlobalLock(memory).cast(), bytes.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(*format, Some(HANDLE(memory.0))).unwrap();
        }
        CloseClipboard().unwrap();
    }
}

fn paste(format: u32) -> Vec<u8> {
    unsafe {
        OpenClipboard(None).unwrap();
        let memory = windows::Win32::Foundation::HGLOBAL(GetClipboardData(format).unwrap().0);
        let size = GlobalSize(memory);
        let bytes = std::slice::from_raw_parts(GlobalLock(memory).cast::<u8>(), size).to_vec();
        let _ = GlobalUnlock(memory);
        CloseClipboard().unwrap();
        bytes
    }
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

const TEXT: u32 = CF_UNICODETEXT.0 as u32;
const OLD_PICTURE: u32 = CF_DIB.0 as u32;

fn next(copied: &Receiver<Content>) -> Content {
    copied.recv_timeout(Duration::from_secs(10)).expect("nothing was told")
}

fn is_quiet(copied: &Receiver<Content>) -> bool {
    copied.recv_timeout(Duration::from_millis(700)).is_err()
}

#[test]
fn clipboard_history() {
    if !on_build_machine() {
        return;
    }
    let format = |name: &str| unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) };
    copy(&[(TEXT, &utf16("from before"))]);
    let (sender, copied) = channel();
    let clipboard = Clipboard::listen(100_000, move |content| drop(sender.send(content))).unwrap();
    assert!(is_quiet(&copied), "told what was there already");

    copy(&[(TEXT, &utf16("Grüße 🎉"))]);
    assert!(next(&copied) == Content::Text("Grüße 🎉".into()));

    // What password managers set.
    let (secret, no, yes) = (utf16("secret"), 0u32.to_le_bytes(), 1u32.to_le_bytes());
    for marker in MARKERS {
        copy(&[(TEXT, &secret), (format(marker), &no)]);
        assert!(is_quiet(&copied), "kept something with {marker}");
    }
    copy(&[(TEXT, &secret), (format(MAY_KEEP), &no)]);
    assert!(is_quiet(&copied), "kept a secret");
    copy(&[(TEXT, &utf16("allowed")), (format(MAY_KEEP), &yes)]);
    assert!(next(&copied) == Content::Text("allowed".into()));
    copy(&[(TEXT, &utf16(&"long ".repeat(50_000)))]);
    assert!(is_quiet(&copied), "kept something too big");

    // A screenshot tool that only knows the old kind: blue above red.
    let pixels = [[200, 10, 10, 0], [200, 10, 10, 0], [10, 10, 200, 0], [10, 10, 200, 0]].concat();
    copy(&[(OLD_PICTURE, &cd_core::clipboard::bitmap(2, 2, &pixels))]);
    let Content::Picture(picture) = next(&copied) else { panic!("not a picture") };
    assert_eq!((picture.width, picture.height), (2, 2));
    say(&format!("a 2x2 picture takes {} bytes", picture.png.len()));

    // Back on the clipboard, as both kinds.
    copy(&[(TEXT, &utf16("something else"))]);
    next(&copied);
    clipboard.put(Content::Picture(picture.clone()));
    assert!(next(&copied) == Content::Picture(picture.clone()), "not the same picture");
    assert!(Picture::new(&paste(format("PNG"))) == Some(picture));
    let back = paste(OLD_PICTURE);
    let opaque: Vec<u8> =
        [[10, 10, 200, 255], [10, 10, 200, 255], [200, 10, 10, 255], [200, 10, 10, 255]].concat();
    assert_eq!(back[40..56], opaque);
    clipboard.put(Content::Text("again".into()));
    assert!(next(&copied) == Content::Text("again".into()));
    assert!(paste(TEXT).starts_with(&utf16("again")));
    assert!(unsafe { IsClipboardFormatAvailable(OLD_PICTURE) }.is_err(), "the picture is still there");

    drop(clipboard);
    std::thread::sleep(Duration::from_millis(300));
    copy(&[(TEXT, &utf16("after"))]);
    assert!(is_quiet(&copied), "still listens");
}

fn mouse(flags: MOUSE_EVENT_FLAGS, x: i32, y: i32) {
    let mi = MOUSEINPUT { dx: x, dy: y, dwFlags: flags, ..Default::default() };
    let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

/// Held for a moment, like a finger does. Let go again, or it would call off the next drag too.
fn escape() {
    for flags in [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP] {
        let ki = KEYBDINPUT { wVk: VK_ESCAPE, dwFlags: flags, ..Default::default() };
        let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } };
        unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn dragging_files_with_the_mouse() {
    if !on_build_machine() {
        return;
    }
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let file = std::env::temp_dir().join(format!("cd-drag-{}.txt", std::process::id()));
    std::fs::write(&file, "hello").unwrap();
    let from = window(0x505050, RECT { left: 100, top: 100, right: 200, bottom: 200 }, WINDOW_EX_STYLE(0));
    let to = window(0x606060, RECT { left: 300, top: 100, right: 400, bottom: 200 }, WINDOW_EX_STYLE(0));
    let seen = Rc::new(RefCell::new(vec![]));
    let news = seen.clone();
    let target = DropTarget::register(to, move |drag| news.borrow_mut().push(drag)).unwrap();

    let drag = |drop: bool| {
        unsafe { SetCursorPos(150, 150) }.unwrap();
        pump(Duration::from_millis(200), None);
        assert_eq!(unsafe { WindowFromPoint(POINT { x: 150, y: 150 }) }, from, "something is in the way");
        mouse(MOUSEEVENTF_LEFTDOWN, 0, 0);
        assert!(pump(Duration::from_secs(5), Some(WM_LBUTTONDOWN)), "no click");
        let hand = std::thread::spawn(move || {
            for x in (150..=350).step_by(10) {
                std::thread::sleep(Duration::from_millis(30));
                let _ = unsafe { SetCursorPos(x, 150) };
                mouse(MOUSEEVENTF_MOVE, 1, 0);
            }
            std::thread::sleep(Duration::from_millis(300));
            if !drop {
                escape();
            }
            mouse(MOUSEEVENTF_LEFTUP, 0, 0);
            // So a drag that never ends cannot hold up everything.
            std::thread::sleep(Duration::from_secs(1));
            escape();
        });
        let taken = drag_out(from, &[file.as_path()]).unwrap();
        hand.join().unwrap();
        taken
    };
    let taken = drag(true);
    let events = seen.take();
    say(&format!("dragged, taken: {taken}, {} events", events.len()));
    assert!(taken);
    assert!(matches!(events[0], Drag::Over { y: 150, .. }), "{:?}", events[0]);
    let Some(Drag::Dropped(files)) = events.last() else { panic!("{events:?}") };
    let name = |path: &PathBuf| path.file_name().unwrap().to_owned();
    assert_eq!(files.iter().map(name).collect::<Vec<_>>(), [name(&file)]);

    assert!(!drag(false), "called off with Escape");
    assert_eq!(seen.take().last(), Some(&Drag::Left));
    assert!(file.exists());
    drop(target);
    assert!(!drag(true), "the window takes no files any more");
    assert_eq!(seen.take(), []);

    for window in [from, to] {
        unsafe { DestroyWindow(window) }.unwrap();
    }
    std::fs::remove_file(file).unwrap();
}

#[test]
fn starting_shows_no_alerts() {
    let (sender, news) = channel();
    let alerts = Alerts::watch(move |alert| drop(sender.send(alert))).unwrap();
    let first = news.recv_timeout(Duration::from_secs(4));
    say(&format!("alerts after starting: {first:?}"));
    assert!(first.is_err());
    drop(alerts);
    // The thread ended, so nobody can send any more.
    let end = news.recv_timeout(Duration::from_secs(10));
    assert_eq!(end, Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
}
