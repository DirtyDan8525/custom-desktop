//! Two desktop widgets, drawn by Windows' compositor: a blue bar, a half see-through green bar and
//! an empty part each. The second one starts left of and above the main screen. For
//! `tests/layer.ps1`.
//!
//! `layer_widget <approach> <x> <y>`. `layer` is what the app uses. `child` (a child of the icons'
//! window) and `owned` (a window that belongs to it) are only here to be compared.

#[cfg(windows)]
mod widget {
    use cd_win::desktop_layer::{EXTRA_STYLE, OnDesktop, STYLE};
    use windows::System::DispatcherQueueController;
    use windows::UI::Color;
    use windows::UI::Composition::Compositor;
    use windows::UI::Composition::Desktop::DesktopWindowTarget;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::MapWindowPoints;
    use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
    use windows::Win32::System::WinRT::{
        CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
    };
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{Interface, Result, w};
    use windows_numerics::{Vector2, Vector3};

    const SIZE: (i32, i32) = (240, 120);

    struct Print;
    impl log::Log for Print {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            println!("{}", record.args());
        }
        fn flush(&self) {}
    }

    unsafe extern "system" fn proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match message {
            WM_LBUTTONDOWN => println!("clicked"),
            WM_ACTIVATE if wparam.0 != 0 => println!("ACTIVATED"),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_DESTROY => println!("DESTROYED"),
            _ => {}
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    fn icons_window() -> Result<HWND> {
        unsafe {
            let shell = GetShellWindow();
            if FindWindowExW(Some(shell), None, w!("SHELLDLL_DefView"), None).is_ok() {
                return Ok(shell);
            }
            let mut host = FindWindowExW(None, None, w!("WorkerW"), None)?;
            while FindWindowExW(Some(host), None, w!("SHELLDLL_DefView"), None).is_err() {
                host = FindWindowExW(None, Some(host), w!("WorkerW"), None)?;
            }
            Ok(host)
        }
    }

    fn window(approach: &str, x: i32, y: i32) -> Result<HWND> {
        let (mut style, mut parent, mut place) = (STYLE, None, [POINT { x, y }]);
        if approach != "layer" {
            parent = Some(icons_window()?);
        }
        if approach == "child" {
            style = WS_CHILD;
            unsafe { MapWindowPoints(None, parent, &mut place) };
        }
        let (class, name, [at]) = (w!("LayerTest.Widget"), w!("Widget"), place);
        unsafe {
            let window = CreateWindowExW(
                EXTRA_STYLE,
                class,
                name,
                style,
                at.x,
                at.y,
                SIZE.0,
                SIZE.1,
                parent,
                None,
                None,
                None,
            )?;
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            if approach == "child" {
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                SetWindowPos(window, Some(HWND_TOP), 0, 0, 0, 0, flags)?;
            }
            Ok(window)
        }
    }

    fn draw(compositor: &Compositor, window: HWND) -> Result<DesktopWindowTarget> {
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(window, true) }?;
        let root = compositor.CreateContainerVisual()?;
        for (x, color) in
            [(0.0, Color { A: 255, R: 0, G: 0, B: 255 }), (80.0, Color { A: 128, R: 0, G: 255, B: 0 })]
        {
            let bar = compositor.CreateSpriteVisual()?;
            bar.SetOffset(Vector3 { x, y: 0.0, z: 0.0 })?;
            bar.SetSize(Vector2 { x: 80.0, y: SIZE.1 as f32 })?;
            bar.SetBrush(&compositor.CreateColorBrushWithColor(color)?)?;
            root.Children()?.InsertAtTop(&bar)?;
        }
        target.SetRoot(&root)?;
        Ok(target)
    }

    pub fn run() -> Result<()> {
        let arguments: Vec<String> = std::env::args().collect();
        let approach = arguments.get(1).map_or("layer", String::as_str);
        let number = |index: usize| arguments.get(index).and_then(|text| text.parse().ok()).unwrap_or(200);
        let _ = log::set_logger(&Print).map(|()| log::set_max_level(log::LevelFilter::Trace));
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
            let _queue: DispatcherQueueController =
                CreateDispatcherQueueController(DispatcherQueueOptions {
                    dwSize: size_of::<DispatcherQueueOptions>() as u32,
                    threadType: DQTYPE_THREAD_CURRENT,
                    apartmentType: DQTAT_COM_STA,
                })?;
            let compositor = Compositor::new()?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                lpszClassName: w!("LayerTest.Widget"),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            RegisterClassW(&class);
            let mut keep = Vec::new();
            for (x, y) in [(number(2), number(3)), (-180, -60)] {
                let window = window(approach, x, y)?;
                let desktop = (approach == "layer").then(|| OnDesktop::new(window)).transpose()?;
                keep.push((draw(&compositor, window)?, desktop));
            }
            println!("ready");
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                DispatchMessageW(&message);
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    widget::run()
}

#[cfg(not(windows))]
fn main() {}
