//! The glass that the dock and the notch are made of: what is behind the window, blurred by
//! Windows, with a thin layer of color on top.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use cd_core::settings::{GlassMode, Look};
use cd_core::tint;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionColorBrush, CompositionRoundedRectangleGeometry, ContainerVisual, SpriteVisual,
};
use windows::UI::ViewManagement::UISettings;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, POWERBROADCAST_SETTING, RegisterPowerSettingNotification, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::SystemServices::GUID_POWER_SAVING_STATUS;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE;
use windows::core::{BOOL, GUID, Interface, Result};
use windows_numerics::{Vector2, Vector3};

use crate::apps;
use crate::studio::{self, Studio, white};

/// Without blur, whatever is behind the glass is sharp, so the color has to cover more of it.
const COVER_WITHOUT_BLUR: f32 = 0.35;

/// Energy saver, which unlike battery saver also exists on desktop computers. Newer than our
/// Windows library.
const GUID_ENERGY_SAVER_STATUS: GUID = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);

thread_local! {
    static LOOK: RefCell<Look> = RefCell::default();
    /// Worked out from the wallpaper, so it is only done again when that changes.
    static COLOR: Cell<tint::Color> = const { Cell::new(tint::NEUTRAL) };
    static ENERGY_SAVER: Cell<bool> = const { Cell::new(false) };
    /// Whether the glass is blurred right now, and why.
    static BLUR: Cell<Option<(bool, &'static str)>> = const { Cell::new(None) };
}

/// Makes Windows tell the main window when saving energy starts and stops.
pub fn watch(window: HWND) {
    for setting in [GUID_POWER_SAVING_STATUS, GUID_ENERGY_SAVER_STATUS] {
        let asked = unsafe {
            RegisterPowerSettingNotification(HANDLE(window.0), &setting, DEVICE_NOTIFY_WINDOW_HANDLE)
        };
        if let Err(error) = asked {
            log::warn!("energy saver changes may go unnoticed: {error}");
        }
    }
}

/// Call with what came with a power message.
pub fn power_changed(setting: &POWERBROADCAST_SETTING) {
    if setting.PowerSetting == GUID_ENERGY_SAVER_STATUS {
        ENERGY_SAVER.set(setting.Data[0] != 0);
    }
}

/// Call before anything draws, and again when the settings changed.
pub fn set_look(look: &Look) {
    let same_color = LOOK.with_borrow(|old| old.glass_color == look.glass_color);
    LOOK.set(look.clone());
    if !same_color {
        read_wallpaper();
    }
}

/// Returns whether the color changed.
pub fn read_wallpaper() -> bool {
    let color = LOOK.with_borrow(|look| apps::glass_color(&look.glass_color));
    COLOR.replace(color) != color
}

/// What decides whether Windows can blur.
#[derive(Debug)]
pub struct Conditions {
    pub transparency: bool,
    pub energy_saver: bool,
    pub software: bool,
}

pub fn conditions(studio: &Studio) -> Conditions {
    let transparency =
        UISettings::new().and_then(|settings| settings.AdvancedEffectsEnabled()).unwrap_or(true);
    let mut power = SYSTEM_POWER_STATUS::default();
    let battery_saver = unsafe { GetSystemPowerStatus(&mut power) }.is_ok() && power.SystemStatusFlag == 1;
    Conditions {
        transparency,
        energy_saver: battery_saver || ENERGY_SAVER.get(),
        software: studio.adapter().1,
    }
}

/// Decides again between blur and simple glass. Returns whether that changed. This is up to us:
/// where Windows cannot blur, its brush comes out solid black.
pub fn decide() -> bool {
    let Some(studio) = studio::existing() else { return false };
    let now = conditions(&studio);
    let (blur, why) = match LOOK.with_borrow(|look| look.glass) {
        GlassMode::Blur => (true, "chosen in the settings"),
        GlassMode::Simple => (false, "chosen in the settings"),
        GlassMode::Auto if !now.transparency => (false, "transparency effects are off"),
        GlassMode::Auto if now.energy_saver => (false, "energy saver is on"),
        GlassMode::Auto if now.software => (false, "there is no real graphics card"),
        GlassMode::Auto => (true, "nothing speaks against it"),
    };
    let before = BLUR.replace(Some((blur, why)));
    if before != Some((blur, why)) {
        log::info!("glass: {}, because: {why}", if blur { "blur" } else { "simple" });
    }
    before.map(|(blur, _)| blur) != Some(blur)
}

/// Whether what is behind the glass is blurred right now.
pub fn is_blurred() -> bool {
    BLUR.get().is_some_and(|(blur, _)| blur)
}

fn allow_blur(window: HWND, on: bool) {
    let on = BOOL::from(on);
    let _ = unsafe { DwmSetWindowAttribute(window, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), 4) };
}

pub struct Glass {
    /// Goes on top of the glass and is cut off at its edges.
    pub inside: ContainerVisual,
    window: HWND,
    hanging: bool,
    /// The part of the window that the glass may use.
    stage: ContainerVisual,
    studio: Rc<Studio>,
    body: ContainerVisual,
    shape: CompositionRoundedRectangleGeometry,
    backdrop: SpriteVisual,
    tint: CompositionColorBrush,
    target: DesktopWindowTarget,
}

impl Drop for Glass {
    /// A window can only have one of these, so it has to be gone before the next one is made.
    fn drop(&mut self) {
        let _ = self.target.Close();
    }
}

impl Glass {
    /// Stays in the middle of the window, from left to right. `hanging` glass is attached to the top
    /// edge, so only its bottom corners are round. Any other stands at the bottom and grows upward.
    pub fn new(studio: Rc<Studio>, window: HWND, hanging: bool) -> Result<Self> {
        let compositor = &studio.compositor;
        allow_blur(window, true);
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(window, true) }?;
        let whole = Vector2 { x: 1.0, y: 1.0 };
        let root = compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(whole)?;
        target.SetRoot(&root)?;

        let stage = compositor.CreateContainerVisual()?;
        stage.SetRelativeSizeAdjustment(whole)?;
        root.Children()?.InsertAtTop(&stage)?;

        let end = if hanging { 0.0 } else { 1.0 };
        let body = compositor.CreateContainerVisual()?;
        body.SetAnchorPoint(Vector2 { x: 0.5, y: end })?;
        body.SetRelativeOffsetAdjustment(Vector3 { x: 0.5, y: end, z: 0.0 })?;
        let shape = compositor.CreateRoundedRectangleGeometry()?;
        body.SetClip(&compositor.CreateGeometricClipWithGeometry(&shape)?)?;
        stage.Children()?.InsertAtTop(&body)?;

        let backdrop = compositor.CreateSpriteVisual()?;
        backdrop.SetRelativeSizeAdjustment(whole)?;
        let tint = compositor.CreateColorBrush()?;
        let color = compositor.CreateSpriteVisual()?;
        color.SetRelativeSizeAdjustment(whole)?;
        color.SetBrush(&tint)?;
        let inside = compositor.CreateContainerVisual()?;
        inside.SetRelativeSizeAdjustment(whole)?;
        let layers = body.Children()?;
        layers.InsertAtTop(&backdrop)?;
        layers.InsertAtTop(&color)?;
        layers.InsertAtTop(&inside)?;

        decide();
        Ok(Self { inside, stage, body, shape, backdrop, tint, target, studio, window, hanging })
    }

    /// Asks Windows for the blur from the start. On some computers it comes out black until this
    /// is done once more. Call `color` afterwards.
    pub fn set_up_again(&self) {
        allow_blur(self.window, false);
        allow_blur(self.window, true);
    }

    /// `darker` adds some black, from 0 to 1, for small text that must stay readable.
    pub fn color(&self, darker: f32) -> Result<()> {
        let (color, strength) = (COLOR.get(), LOOK.with_borrow(|look| look.glass_strength));
        let blur = is_blurred();
        if blur {
            self.backdrop.SetBrush(&self.studio.compositor.CreateHostBackdropBrush()?)?;
        } else {
            self.backdrop.SetBrush(None)?;
        }
        let cover = |alpha: f32, more: f32| alpha + (1.0 - alpha) * more;
        let own = f32::from(tint::alpha(strength)) / 255.0;
        let own = if blur { own } else { cover(own, COVER_WITHOUT_BLUR) };
        // Clear glass was asked for on purpose, so then there is less black as well.
        let all = cover(own, darker * (strength as f32 / 45.0).min(1.0));
        let part = |value: u8| (f32::from(value) * own / all.max(0.001)).round() as u8;
        self.tint.SetColor(Color {
            A: (all * 255.0).round() as u8,
            R: part(color.r),
            G: part(color.g),
            B: part(color.b),
        })
    }

    /// Leaves this much of the window free below the glass.
    pub fn stand(&self, gap: f32) -> Result<()> {
        self.stage.SetSize(Vector2 { x: 0.0, y: -gap })
    }

    /// Flows into a new size.
    pub fn flow(&self, width: f32, height: f32, radius: f32, time: Duration) -> Result<()> {
        let studio = &self.studio;
        studio.glide(&self.body.cast()?, "Size", Vector2 { x: width, y: height }, time)?;
        // The round top corners of hanging glass are above the screen edge.
        let above = if self.hanging { radius } else { 0.0 };
        let shape = self.shape.cast()?;
        studio.glide(&shape, "Offset", Vector2 { x: 0.0, y: -above }, time)?;
        studio.glide(&shape, "Size", Vector2 { x: width, y: height + above }, time)?;
        studio.glide(&shape, "CornerRadius", Vector2 { x: radius, y: radius }, time)
    }

    /// Moves all of it up or down inside the window.
    pub fn slide(&self, from: Option<f32>, to: f32, time: Duration) -> Result<()> {
        self.studio.slide(&self.body.cast()?, "Offset.Y", from, to, time)
    }

    /// Light caught by the edge, from top to bottom. Follows the shape by itself.
    pub fn rim(&self, lights: &[(f32, u8)]) -> Result<()> {
        let compositor = &self.studio.compositor;
        let light = compositor.CreateLinearGradientBrush()?;
        light.SetStartPoint(Vector2 { x: 0.5, y: 0.0 })?;
        light.SetEndPoint(Vector2 { x: 0.5, y: 1.0 })?;
        for &(place, strength) in lights {
            let stop = compositor.CreateColorGradientStopWithOffsetAndColor(place, white(strength))?;
            light.ColorStops()?.Append(&stop)?;
        }
        let line = compositor.CreateSpriteShapeWithGeometry(&self.shape)?;
        line.SetStrokeBrush(&light)?;
        // The outer half is cut off.
        line.SetStrokeThickness(2.0)?;
        let drawing = compositor.CreateShapeVisual()?;
        drawing.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        drawing.Shapes()?.Append(&line)?;
        self.body.Children()?.InsertAtTop(&drawing)
    }
}
