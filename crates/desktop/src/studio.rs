//! What everything we draw has in common. There is one compositor and one graphics device for the
//! whole app. Windows' own compositor does the glass, the rounding and the animations, so once
//! something is on screen we use no processor time until it changes.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::time::Duration;

use cd_core::notch_layout::Rect;
use windows::Foundation::Size;
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::System::DispatcherQueueController;
use windows::UI::Color;
use windows::UI::Composition::{
    AnimationIterationBehavior, CompositionDrawingSurface, CompositionEasingFunction,
    CompositionGraphicsDevice, CompositionObject, Compositor, ShapeVisual, SpriteVisual, Visual,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{D2D1CreateDevice, ID2D1Device, ID2D1DeviceContext};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device, ID3D11Device4,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice,
};
use windows::Win32::System::Threading::{
    CreateEventW, INFINITE, RegisterWaitForSingleObject, UnregisterWaitEx, WT_EXECUTEONLYONCE,
};
use windows::Win32::System::WinRT::Composition::{
    ICompositionDrawingSurfaceInterop, ICompositionGraphicsDeviceInterop, ICompositorInterop,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    WM_APP,
};
use windows::core::{BOOL, HSTRING, Interface, Result, h};
use windows_numerics::{Matrix3x2, Vector2, Vector3};
use windows_time::TimeSpan;

use crate::app;
use crate::apps::Picture;
use crate::pen::{Fonts, Pen};

/// Sent to the app's main window when the graphics driver restarted.
pub const GRAPHICS_LOST: u32 = WM_APP + 3;

thread_local! {
    static STUDIO: RefCell<Weak<Studio>> = const { RefCell::new(Weak::new()) };
    /// From the settings. Empty is the one of Windows.
    static FONT: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn white(alpha: u8) -> Color {
    Color { A: alpha, R: 255, G: 255, B: 255 }
}

/// Windows lists its own stand-in for a graphics card twice, and only one of them admits it. The
/// maker of both is Microsoft.
pub fn is_software(card: &DXGI_ADAPTER_DESC1) -> bool {
    card.VendorId == 0x1414 || card.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0
}

/// A drawing device that tells us when the driver takes it away, so nobody has to keep asking.
struct Graphics {
    device: ID3D11Device,
    adapter: String,
    /// Windows draws with the processor, because there is no real graphics card.
    software: bool,
    event: HANDLE,
    wait: HANDLE,
    cookie: Option<u32>,
}

impl Graphics {
    fn new() -> Result<Self> {
        let create = |kind| {
            let mut device = None;
            unsafe {
                D3D11CreateDevice(
                    None,
                    kind,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                )?;
            }
            device.ok_or_else(windows::core::Error::empty)
        };
        let device: ID3D11Device =
            create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))?;
        let about = device
            .cast::<IDXGIDevice>()
            .and_then(|device| unsafe { device.GetAdapter() }?.cast::<IDXGIAdapter1>())
            .and_then(|adapter| unsafe { adapter.GetDesc1() })
            .unwrap_or_default();
        let name = String::from_utf16_lossy(&about.Description);
        let mut graphics = Self {
            device,
            adapter: name.trim_end_matches('\0').to_owned(),
            software: is_software(&about),
            event: HANDLE::default(),
            wait: HANDLE::default(),
            cookie: None,
        };
        if let Err(error) = graphics.listen() {
            log::warn!("graphics driver restarts will go unnoticed: {error}");
        }
        Ok(graphics)
    }

    fn listen(&mut self) -> Result<()> {
        unsafe extern "system" fn lost(_: *mut c_void, _: u8) {
            let _ = unsafe { PostMessageW(app::main_window(), GRAPHICS_LOST, WPARAM(0), LPARAM(0)) };
        }
        unsafe {
            self.event = CreateEventW(None, true, false, None)?;
            RegisterWaitForSingleObject(
                &mut self.wait,
                self.event,
                Some(lost),
                None,
                INFINITE,
                WT_EXECUTEONLYONCE,
            )?;
            self.cookie = Some(self.device.cast::<ID3D11Device4>()?.RegisterDeviceRemovedEvent(self.event)?);
        }
        Ok(())
    }

    fn drawing(&self) -> Result<ID2D1Device> {
        unsafe { D2D1CreateDevice(&self.device.cast::<IDXGIDevice>()?, None) }
    }
}

impl Drop for Graphics {
    fn drop(&mut self) {
        unsafe {
            if let (Some(cookie), Ok(device)) = (self.cookie, self.device.cast::<ID3D11Device4>()) {
                device.UnregisterDeviceRemoved(cookie);
            }
            if !self.wait.is_invalid() {
                let _ = UnregisterWaitEx(self.wait, None);
            }
            if !self.event.is_invalid() {
                let _ = CloseHandle(self.event);
            }
        }
    }
}

pub struct Studio {
    pub compositor: Compositor,
    pub fonts: Fonts,
    device: CompositionGraphicsDevice,
    graphics: RefCell<Graphics>,
    /// How often the graphics device was replaced. Surfaces from before that are empty.
    generation: Cell<u32>,
    _queue: Option<DispatcherQueueController>,
}

/// The one studio of this app. It goes away when nothing uses it any more.
pub fn get() -> Result<Rc<Studio>> {
    if let Some(studio) = existing() {
        return Ok(studio);
    }
    let studio = Rc::new(Studio::new()?);
    STUDIO.set(Rc::downgrade(&studio));
    Ok(studio)
}

pub fn existing() -> Option<Rc<Studio>> {
    STUDIO.with_borrow(Weak::upgrade)
}

/// Call before anything draws, and again when the settings changed. Everybody draws again then.
pub fn set_font(family: &str) {
    if FONT.replace(family.to_owned()) != family
        && let Some(studio) = existing()
    {
        studio.fonts.choose(family);
    }
}

/// Makes a new graphics device after a driver restart. Everybody has to draw again after this.
pub fn revive() {
    let Some(studio) = existing() else { return };
    if let Err(error) = studio.replace_device() {
        log::error!("could not start drawing again: {error}");
    }
}

impl Studio {
    fn new() -> Result<Self> {
        // The compositor needs one of these per thread. It is already there the second time.
        let queue = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })
        }
        .ok();
        let compositor = Compositor::new()?;
        let graphics = Graphics::new()?;
        let device =
            unsafe { compositor.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&graphics.drawing()?)? };
        Ok(Self {
            fonts: FONT.with_borrow(|font| Fonts::new(font))?,
            compositor,
            device,
            graphics: RefCell::new(graphics),
            generation: Cell::new(0),
            _queue: queue,
        })
    }

    fn replace_device(&self) -> Result<()> {
        let graphics = Graphics::new()?;
        let interop: ICompositionGraphicsDeviceInterop = self.device.cast()?;
        unsafe { interop.SetRenderingDevice(&graphics.drawing()?) }?;
        self.graphics.replace(graphics);
        self.generation.set(self.generation.get() + 1);
        Ok(())
    }

    pub fn generation(&self) -> u32 {
        self.generation.get()
    }

    /// The name of the graphics card, and whether it is not a real one.
    pub fn adapter(&self) -> (String, bool) {
        let graphics = self.graphics.borrow();
        (graphics.adapter.clone(), graphics.software)
    }

    /// An empty picture that `paint` can fill.
    pub fn surface(&self, width: u32, height: u32) -> Result<CompositionDrawingSurface> {
        self.device.CreateDrawingSurface(
            Size { Width: width as f32, Height: height as f32 },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )
    }

    /// Draws the whole surface again. `scale` is how many pixels one unit of the pen is.
    pub fn paint(
        &self,
        surface: &CompositionDrawingSurface,
        scale: f32,
        draw: impl FnOnce(&Pen<'_>) -> Result<()>,
    ) -> Result<()> {
        let drawing: ICompositionDrawingSurfaceInterop = surface.cast()?;
        unsafe {
            let mut offset = POINT::default();
            let context: ID2D1DeviceContext = drawing.BeginDraw(None, &mut offset)?;
            let result = (|| {
                let place = Matrix3x2::translation(offset.x as f32, offset.y as f32);
                context.SetTransform(&(Matrix3x2::scale(scale, scale) * place));
                context.Clear(Some(&D2D1_COLOR_F::default()));
                draw(&Pen::new(&context, &self.fonts)?)
            })();
            drawing.EndDraw()?;
            result
        }
    }

    pub fn picture(&self, picture: &Picture) -> Result<CompositionDrawingSurface> {
        let surface = self.surface(picture.width, picture.height)?;
        let whole = Rect::new(0.0, 0.0, picture.width as f32, picture.height as f32);
        self.paint(&surface, 1.0, |pen| pen.picture(picture, &whole, 0.0, 1.0))?;
        Ok(surface)
    }

    /// A plain rounded box.
    pub fn block(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        color: Color,
    ) -> Result<SpriteVisual> {
        let block = self.compositor.CreateSpriteVisual()?;
        block.SetOffset(Vector3 { x, y, z: 0.0 })?;
        block.SetSize(Vector2 { x: width, y: height })?;
        block.SetBrush(&self.compositor.CreateColorBrushWithColor(color)?)?;
        if radius > 0.0 {
            self.round(&block.cast()?, width, height, radius)?;
        }
        Ok(block)
    }

    pub fn round(&self, visual: &Visual, width: f32, height: f32, radius: f32) -> Result<()> {
        let shape = self.compositor.CreateRoundedRectangleGeometry()?;
        shape.SetSize(Vector2 { x: width, y: height })?;
        shape.SetCornerRadius(Vector2 { x: radius, y: radius })?;
        visual.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&shape)?)
    }

    /// A rounded box with smooth edges, also when it is tiny.
    pub fn shape(&self, width: f32, height: f32, radius: f32, color: Color) -> Result<ShapeVisual> {
        let outline = self.compositor.CreateRoundedRectangleGeometry()?;
        outline.SetSize(Vector2 { x: width, y: height })?;
        outline.SetCornerRadius(Vector2 { x: radius, y: radius })?;
        let filled = self.compositor.CreateSpriteShapeWithGeometry(&outline)?;
        filled.SetFillBrush(&self.compositor.CreateColorBrushWithColor(color)?)?;
        let shape = self.compositor.CreateShapeVisual()?;
        shape.SetSize(Vector2 { x: width, y: height })?;
        shape.Shapes()?.Append(&filled)?;
        Ok(shape)
    }

    /// Quick at first and then gently to a stop.
    fn soft(&self) -> Result<CompositionEasingFunction> {
        let (start, end) = (Vector2 { x: 0.16, y: 1.0 }, Vector2 { x: 0.3, y: 1.0 });
        self.compositor.CreateCubicBezierEasingFunction(start, end)?.cast()
    }

    /// Glides from wherever it is now to a new value. All of these are over at once if animations
    /// are switched off in Windows.
    pub fn glide(&self, what: &CompositionObject, property: &str, to: Vector2, time: Duration) -> Result<()> {
        let animation = self.compositor.CreateVector2KeyFrameAnimation()?;
        animation.InsertKeyFrameWithEasingFunction(1.0, to, &self.soft()?)?;
        animation.SetDuration(span(time))?;
        what.StartAnimation(&HSTRING::from(property), &animation)
    }

    /// The same for one number, such as `Offset.X`. `from` is for things that just appeared.
    pub fn slide(
        &self,
        what: &Visual,
        property: &str,
        from: Option<f32>,
        to: f32,
        time: Duration,
    ) -> Result<()> {
        let animation = self.compositor.CreateScalarKeyFrameAnimation()?;
        if let Some(from) = from {
            animation.InsertKeyFrame(0.0, from)?;
        }
        animation.InsertKeyFrameWithEasingFunction(1.0, to, &self.soft()?)?;
        animation.SetDuration(span(time))?;
        what.StartAnimation(&HSTRING::from(property), &animation)
    }

    /// Changes the size around the middle of the visual.
    pub fn scale(&self, what: &Visual, from: Option<f32>, to: f32, time: Duration) -> Result<()> {
        let size = |part: f32| Vector3 { x: part, y: part, z: 1.0 };
        let animation = self.compositor.CreateVector3KeyFrameAnimation()?;
        if let Some(from) = from {
            animation.InsertKeyFrame(0.0, size(from))?;
        }
        animation.InsertKeyFrameWithEasingFunction(1.0, size(to), &self.soft()?)?;
        animation.SetDuration(span(time))?;
        what.StartAnimation(h!("Scale"), &animation)
    }

    /// Hops up this high a few times and ends where it started.
    pub fn bounce(&self, what: &Visual, from: f32, high: f32) -> Result<()> {
        if !moves() {
            return Ok(());
        }
        let ease = |a: f32, b: f32, c: f32, d: f32| {
            self.compositor.CreateCubicBezierEasingFunction(Vector2 { x: a, y: b }, Vector2 { x: c, y: d })
        };
        let (up, down) = (ease(0.2, 0.6, 0.4, 1.0)?, ease(0.6, 0.0, 0.8, 0.4)?);
        let animation = self.compositor.CreateScalarKeyFrameAnimation()?;
        animation.InsertKeyFrameWithEasingFunction(0.3, from - high, &up)?;
        animation.InsertKeyFrameWithEasingFunction(0.6, from, &down)?;
        animation.InsertKeyFrameWithEasingFunction(0.77, from - high * 0.3, &up)?;
        animation.InsertKeyFrameWithEasingFunction(0.94, from, &down)?;
        animation.InsertKeyFrame(1.0, from)?;
        animation.SetDuration(span(Duration::from_millis(760)))?;
        animation.SetIterationBehavior(AnimationIterationBehavior::Count)?;
        animation.SetIterationCount(3)?;
        what.StartAnimation(h!("Offset.Y"), &animation)
    }

    /// Up and down for as long as it is there, each `kind` a little differently.
    pub fn dance(&self, what: &Visual, kind: usize) -> Result<()> {
        const HEIGHTS: [[f32; 5]; 4] = [
            [0.35, 0.8, 0.45, 1.0, 0.35],
            [0.9, 0.4, 1.0, 0.55, 0.9],
            [0.5, 1.0, 0.3, 0.75, 0.5],
            [0.7, 0.3, 0.85, 0.4, 0.7],
        ];
        let heights = HEIGHTS[kind % HEIGHTS.len()];
        let size = |part: f32| Vector3 { x: 1.0, y: part, z: 1.0 };
        what.SetScale(size(heights[0]))?;
        if !moves() {
            return Ok(());
        }
        let gentle = self
            .compositor
            .CreateCubicBezierEasingFunction(Vector2 { x: 0.4, y: 0.0 }, Vector2 { x: 0.6, y: 1.0 })?;
        let animation = self.compositor.CreateVector3KeyFrameAnimation()?;
        for (index, height) in heights.into_iter().enumerate() {
            animation.InsertKeyFrameWithEasingFunction(index as f32 / 4.0, size(height), &gentle)?;
        }
        animation.SetDuration(span(Duration::from_millis(1300 + 170 * kind as u64)))?;
        animation.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        what.StartAnimation(h!("Scale"), &animation)
    }

    pub fn fade(&self, what: &Visual, to: f32, wait: Duration, time: Duration) -> Result<()> {
        let animation = self.compositor.CreateScalarKeyFrameAnimation()?;
        animation.InsertKeyFrame(1.0, to)?;
        animation.SetDuration(span(time))?;
        let wait = if moves() { wait } else { Duration::ZERO };
        animation.SetDelayTime(TimeSpan { duration: wait.as_micros() as i64 * 10 })?;
        what.StartAnimation(h!("Opacity"), &animation)
    }
}

/// False if animations are switched off in Windows.
pub fn moves() -> bool {
    let mut on = BOOL::from(true);
    let place = Some((&raw mut on).cast());
    let flags = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, place, flags) };
    on.as_bool()
}

/// Windows counts time in steps of 100 nanoseconds. An animation has to take at least 1 ms.
fn span(time: Duration) -> TimeSpan {
    let time = if moves() { time } else { Duration::ZERO };
    TimeSpan { duration: time.as_micros().max(1_000) as i64 * 10 }
}
