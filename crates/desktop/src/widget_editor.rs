//! A small box to type in: a note, a new task, a place or a calendar address. It is there only while
//! somebody types. What is typed is never logged.

use std::cell::RefCell;
use std::sync::Once;

use cd_core::widget::placement::monitor_at;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET, DT_END_ELLIPSIS, DT_SINGLELINE,
    DT_VCENTER, DeleteObject, DrawTextW, FillRect, HBRUSH, HDC, HFONT, SelectObject, SetBkColor, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE,
    ES_WANTRETURN, GetClientRect, GetCursorPos, GetWindowTextLengthW, GetWindowTextW, IDC_ARROW, LoadCursorW,
    PostMessageW, RegisterClassW, SW_SHOW, SendMessageW, SetForegroundWindow, ShowWindow, WA_INACTIVE,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_APP, WM_CHAR, WM_CTLCOLOREDIT, WM_ERASEBKGND, WM_KEYDOWN,
    WM_SETFONT, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::{studio, widget_screens};

const CLASS: PCWSTR = w!("CustomDesktop.Editor");
const SELECT: u32 = 0x00B1;
/// `wparam` is 1 to use the text and 0 to forget it.
const FINISH: u32 = WM_APP + 1;

/// How the box looks.
pub struct Look {
    /// In pixels on the screen.
    pub place: RECT,
    /// Above the text. Empty for a note, which fills the whole box.
    pub title: String,
    pub font: String,
    /// In pixels.
    pub size: f32,
    pub text: [u8; 3],
    pub paper: [u8; 3],
    pub lines: bool,
}

type Done = Box<dyn FnOnce(String)>;

struct Editor {
    window: HWND,
    field: HWND,
    brush: HBRUSH,
    fonts: [HFONT; 2],
    look: Look,
    done: Done,
}

thread_local! {
    static EDITOR: RefCell<Option<Editor>> = const { RefCell::new(None) };
}

fn rgb([red, green, blue]: [u8; 3]) -> COLORREF {
    COLORREF(u32::from(red) | u32::from(green) << 8 | u32::from(blue) << 16)
}

fn font(family: &str, size: f32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -(size.round() as i32),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            Default::default(),
            Default::default(),
            CLEARTYPE_QUALITY,
            0,
            &HSTRING::from(family),
        )
    }
}

/// Opens the box. `done` gets the text, unless the person pressed Escape. Clicking somewhere else
/// keeps a note, and forgets anything else.
pub fn open(look: Look, text: &str, done: impl FnOnce(String) + 'static) -> Result<()> {
    static REGISTER: Once = Once::new();
    close(true);
    unsafe {
        let module = GetModuleHandleW(None)?.into();
        REGISTER.call_once(|| {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: module,
                lpszClassName: CLASS,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                ..Default::default()
            };
            RegisterClassW(&class);
        });
        let RECT { left, top, right, bottom } = look.place;
        let (width, height) = (right - left, bottom - top);
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS,
            w!("Custom Desktop"),
            WS_POPUP | WS_CLIPCHILDREN,
            left,
            top,
            width,
            height,
            None,
            None,
            Some(module),
            None,
        )?;
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const round).cast(),
            size_of_val(&round) as u32,
        );
        let line = (look.size * 1.4) as i32;
        let (inset, from) = if look.title.is_empty() { (0, 0) } else { (look.size as i32, line * 2) };
        let style = if look.lines { ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN } else { ES_AUTOHSCROLL };
        // The field wants both characters at the end of a line.
        let start = HSTRING::from(text.replace("\r\n", "\n").replace('\n', "\r\n"));
        let field = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            &start,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style as u32),
            inset,
            from,
            width - inset * 2,
            if look.lines { height - from } else { line },
            Some(window),
            None,
            Some(module),
            None,
        )
        .inspect_err(|_| {
            let _ = DestroyWindow(window);
        })?;
        let fonts = [font(&look.font, look.size, 400), font(&look.font, look.size * 0.86, 600)];
        SendMessageW(field, WM_SETFONT, Some(WPARAM(fonts[0].0 as usize)), Some(LPARAM(0)));
        let _ = SetWindowSubclass(field, Some(field_proc), 1, 0);
        let brush = CreateSolidBrush(rgb(look.paper));
        EDITOR.set(Some(Editor { window, field, brush, fonts, look, done: Box::new(done) }));
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(field));
        SendMessageW(field, SELECT, Some(WPARAM(start.len())), Some(LPARAM(start.len() as isize)));
    }
    Ok(())
}

/// Asks for one line of text, close to the mouse.
pub fn ask(title: &str, done: impl FnOnce(String) + 'static) {
    let mut mouse = POINT::default();
    let _ = unsafe { GetCursorPos(&mut mouse) };
    let (x, y) = (mouse.x as f32, mouse.y as f32);
    let monitors = widget_screens::all();
    let Some(on) = monitor_at(&monitors, x, y) else { return };
    let (area, scale) = (on.area, on.scale);
    let (width, height) = (340.0 * scale, 78.0 * scale);
    let left = (x - width / 2.0).clamp(area.x, (area.right() - width).max(area.x));
    let top = (y - height / 2.0).clamp(area.y, (area.bottom() - height).max(area.y));
    let [_, font] = studio::get().map(|studio| studio.fonts.families()).unwrap_or_default();
    let look = Look {
        place: RECT {
            left: left as i32,
            top: top as i32,
            right: (left + width) as i32,
            bottom: (top + height) as i32,
        },
        title: title.to_owned(),
        font,
        size: 15.0 * scale,
        text: [245, 246, 248],
        paper: [36, 38, 44],
        lines: false,
    };
    if let Err(error) = open(look, "", done) {
        log::error!("could not open a box to type in: {error}");
    }
}

/// Closes the box if it is open.
pub fn close(keep: bool) {
    let Some(editor) = EDITOR.take() else { return };
    let text = unsafe {
        let mut text = vec![0u16; GetWindowTextLengthW(editor.field) as usize + 1];
        let length = GetWindowTextW(editor.field, &mut text);
        let _ = DestroyWindow(editor.window);
        let _ = DeleteObject(editor.brush.into());
        for font in editor.fonts {
            let _ = DeleteObject(font.into());
        }
        String::from_utf16_lossy(&text[..length as usize]).replace("\r\n", "\n")
    };
    if keep {
        (editor.done)(text);
    }
}

unsafe extern "system" fn field_proc(
    field: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let (lines, window) = EDITOR.with_borrow(|editor| {
        editor.as_ref().map_or((true, HWND::default()), |editor| (editor.look.lines, editor.window))
    });
    let held = || unsafe { GetKeyState(VK_CONTROL.0.into()) } < 0;
    let finish = |keep: usize| {
        let _ = unsafe { PostMessageW(Some(window), FINISH, WPARAM(keep), LPARAM(0)) };
        LRESULT(0)
    };
    match message {
        WM_KEYDOWN if wparam.0 == usize::from(VK_ESCAPE.0) => return finish(usize::from(lines)),
        WM_KEYDOWN if wparam.0 == usize::from(VK_RETURN.0) && (!lines || held()) => return finish(1),
        // These would beep.
        WM_CHAR if wparam.0 == 27 || (wparam.0 == 13 && !lines) => return LRESULT(0),
        _ => {}
    }
    unsafe { DefSubclassProc(field, message, wparam, lparam) }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        FINISH => close(wparam.0 != 0),
        WM_ACTIVATE if wparam.0 as u32 & 0xffff == WA_INACTIVE => {
            let note = EDITOR.try_with(|editor| {
                editor
                    .try_borrow()
                    .is_ok_and(|editor| editor.as_ref().is_some_and(|editor| editor.look.lines))
            });
            let keep = usize::from(note.unwrap_or(false));
            let _ = unsafe { PostMessageW(Some(window), FINISH, WPARAM(keep), LPARAM(0)) };
        }
        WM_CTLCOLOREDIT => {
            let brush = EDITOR.with_borrow(|editor| {
                let editor = editor.as_ref()?;
                let context = HDC(wparam.0 as _);
                unsafe {
                    SetTextColor(context, rgb(editor.look.text));
                    SetBkColor(context, rgb(editor.look.paper));
                }
                Some(editor.brush)
            });
            if let Some(brush) = brush {
                return LRESULT(brush.0 as isize);
            }
        }
        WM_ERASEBKGND => {
            EDITOR.with_borrow(|editor| {
                let Some(editor) = editor else { return };
                let (context, mut all) = (HDC(wparam.0 as _), RECT::default());
                unsafe {
                    let _ = GetClientRect(window, &mut all);
                    FillRect(context, &all, editor.brush);
                    // Windows crashes on text without letters.
                    if editor.look.title.is_empty() {
                        return;
                    }
                    let size = editor.look.size as i32;
                    let old = SelectObject(context, editor.fonts[1].into());
                    SetTextColor(context, rgb(editor.look.text));
                    SetBkMode(context, TRANSPARENT);
                    let mut title: Vec<u16> = editor.look.title.encode_utf16().collect();
                    let mut place =
                        RECT { left: size, top: size / 2, right: all.right - size, bottom: size * 5 / 2 };
                    DrawTextW(context, &mut title, &mut place, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                    SelectObject(context, old);
                }
            });
            return LRESULT(1);
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}
