//! The glass that the dock and the notch are made of: what is behind the window, blurred by
//! Windows, with a thin layer of color on top.

use std::cell::Cell;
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

use crate::studio::{self, Studio, white};

/// Without blur, whatever is behind the glass is sharp, so the color has to cover more of it.
const COVER_WITHOUT_BLUR: f32 = 0.35;

/// Energy saver, which unlike battery saver also exists on desktop computers. Newer than our
/// Windows library.
const GUID_ENERGY_SAVER_STATUS: GUID = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);

thread_local! {
    static MODE: Cell<GlassMode> = const { Cell::new(GlassMode::Auto) };
    static ENERGY_SAVER: Cell<bool> = const { Cell::new(false) };
    /// Whether the glass is blurred right now.
    static BLUR: Cell<Option<bool>> = const { Cell::new(None) };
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

pub fn set_mode(mode: GlassMode) {
    MODE.set(mode);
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

/// Decides again between blur and simple glass. Returns whether that changed. Windows does not
/// fall back by itself: where it cannot blur, its brush comes out solid black.
pub fn decide() -> bool {
    let Some(studio) = studio::existing() else { return false };
    let now = conditions(&studio);
    let (blur, why) = match MODE.get() {
        GlassMode::Blur => (true, "chosen in the settings"),
        GlassMode::Simple => (false, "chosen in the settings"),
        GlassMode::Auto if now.software => (false, "there is no real graphics card"),
        GlassMode::Auto if !now.transparency => (false, "transparency effects are off"),
        GlassMode::Auto if now.energy_saver => (false, "energy saver is on"),
        GlassMode::Auto => (true, "nothing speaks against it"),
    };
    let changed = BLUR.replace(Some(blur)) != Some(blur);
    if changed {
        log::info!("glass: {}, because: {why}", if blur { "blur" } else { "simple" });
    }
    changed
}

pub struct Glass {
    /// Goes on top of the glass and is cut off at its edges.
    pub inside: ContainerVisual,
    studio: Rc<Studio>,
    body: ContainerVisual,
    shape: CompositionRoundedRectangleGeometry,
    backdrop: SpriteVisual,
    tint: CompositionColorBrush,
    _target: DesktopWindowTarget,
}

impl Glass {
    /// `hanging` glass is attached to the top edge: only its bottom corners are round, and it
    /// stays in the middle of the window.
    pub fn new(studio: Rc<Studio>, window: HWND, hanging: bool) -> Result<Self> {
        let compositor = &studio.compositor;
        let on: BOOL = true.into();
        let target = unsafe {
            let _ = DwmSetWindowAttribute(window, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), 4);
            compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(window, true)?
        };
        let whole = Vector2 { x: 1.0, y: 1.0 };
        let root = compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(whole)?;
        target.SetRoot(&root)?;

        let body = compositor.CreateContainerVisual()?;
        if hanging {
            body.SetAnchorPoint(Vector2 { x: 0.5, y: 0.0 })?;
            body.SetRelativeOffsetAdjustment(Vector3 { x: 0.5, y: 0.0, z: 0.0 })?;
        }
        let shape = compositor.CreateRoundedRectangleGeometry()?;
        body.SetClip(&compositor.CreateGeometricClipWithGeometry(&shape)?)?;
        root.Children()?.InsertAtTop(&body)?;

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
        Ok(Self { inside, body, shape, backdrop, tint, _target: target, studio })
    }

    /// `darker` adds some black, from 0 to 1, for small text that must stay readable.
    pub fn color(&self, look: &Look, color: tint::Color, darker: f32) -> Result<()> {
        let blur = BLUR.get() == Some(true);
        if blur {
            self.backdrop.SetBrush(&self.studio.compositor.CreateHostBackdropBrush()?)?;
        } else {
            self.backdrop.SetBrush(None)?;
        }
        let cover = |alpha: f32, more: f32| alpha + (1.0 - alpha) * more;
        let own = f32::from(tint::alpha(look.glass_strength)) / 255.0;
        let own = if blur { own } else { cover(own, COVER_WITHOUT_BLUR) };
        // Clear glass was asked for on purpose, so then there is less black as well.
        let all = cover(own, darker * (look.glass_strength as f32 / 45.0).min(1.0));
        let part = |value: u8| (f32::from(value) * own / all.max(0.001)).round() as u8;
        self.tint.SetColor(Color {
            A: (all * 255.0).round() as u8,
            R: part(color.r),
            G: part(color.g),
            B: part(color.b),
        })
    }

    /// Cuts the glass to size right away.
    pub fn resize(&self, width: f32, height: f32, radius: f32) -> Result<()> {
        self.body.SetSize(Vector2 { x: width, y: height })?;
        self.shape.SetSize(Vector2 { x: width, y: height })?;
        self.shape.SetCornerRadius(Vector2 { x: radius, y: radius })
    }

    /// The same for hanging glass, but flowing into the new shape.
    pub fn flow(&self, width: f32, height: f32, radius: f32, time: Duration) -> Result<()> {
        let studio = &self.studio;
        studio.glide(&self.body.cast()?, "Size", Vector2 { x: width, y: height }, time)?;
        // The round top corners are above the screen edge.
        let (shape, tall) = (self.shape.cast()?, height + radius);
        studio.glide(&shape, "Offset", Vector2 { x: 0.0, y: -radius }, time)?;
        studio.glide(&shape, "Size", Vector2 { x: width, y: tall }, time)?;
        studio.glide(&shape, "CornerRadius", Vector2 { x: radius, y: radius }, time)
    }

    /// Light caught by the edge, strongest at the bottom. Follows the shape by itself.
    pub fn rim(&self) -> Result<()> {
        let compositor = &self.studio.compositor;
        let light = compositor.CreateLinearGradientBrush()?;
        light.SetStartPoint(Vector2 { x: 0.5, y: 0.0 })?;
        light.SetEndPoint(Vector2 { x: 0.5, y: 1.0 })?;
        for (place, strength) in [(0.0, 14), (0.55, 26), (1.0, 84)] {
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
