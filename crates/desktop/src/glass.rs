//! Drawing. Windows' own compositor does the glass, the rounding and the animations, so once
//! something is on screen we use no processor time until it changes.

use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::time::Duration;

use cd_core::dock::{Item, Layout};
use windows::Foundation::Size;
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::System::DispatcherQueueController;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionDrawingSurface, CompositionGraphicsDevice, Compositor, ContainerVisual, SpriteVisual, Visual,
};
use windows::Win32::Foundation::{HMODULE, HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1CreateDevice, ID2D1DeviceContext,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Composition::{
    ICompositionDrawingSurfaceInterop, ICompositorDesktopInterop, ICompositorInterop,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};
use windows::core::{BOOL, Interface, Result, h};
use windows_numerics::{Matrix3x2, Vector2, Vector3};

use crate::apps::{self, Picture};

const HOVER: f32 = 1.14;
const PRESSED: f32 = 0.92;

fn white(alpha: u8) -> Color {
    Color { A: alpha, R: 255, G: 255, B: 255 }
}

fn graphics_device() -> Result<ID3D11Device> {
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
    create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))
}

pub struct Glass {
    icons: HashMap<(String, i32), CompositionDrawingSurface>,
    hoverable: Vec<Visual>,
    root: ContainerVisual,
    device: CompositionGraphicsDevice,
    graphics: ID3D11Device,
    compositor: Compositor,
    _target: DesktopWindowTarget,
    _queue: Option<DispatcherQueueController>,
}

impl Glass {
    pub fn new(window: HWND) -> Result<Self> {
        unsafe {
            // The compositor needs one of these per thread. It is already there on a rebuild.
            let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })
            .ok();
            let on: BOOL = true.into();
            let _ = DwmSetWindowAttribute(window, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), 4);

            let compositor = Compositor::new()?;
            let target =
                compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(window, true)?;
            let root = compositor.CreateContainerVisual()?;
            target.SetRoot(&root)?;

            let graphics = graphics_device()?;
            let drawing = D2D1CreateDevice(&graphics.cast::<IDXGIDevice>()?, None)?;
            let device = compositor.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&drawing)?;
            Ok(Self {
                icons: HashMap::new(),
                hoverable: Vec::new(),
                root,
                device,
                graphics,
                compositor,
                _target: target,
                _queue: queue,
            })
        }
    }

    /// True after a graphics driver restart, when everything has to be made again.
    pub fn lost(&self) -> bool {
        unsafe { self.graphics.GetDeviceRemovedReason() }.is_err()
    }

    fn surface(&self, picture: &Picture) -> Result<CompositionDrawingSurface> {
        let size = Size { Width: picture.width as f32, Height: picture.height as f32 };
        let surface = self.device.CreateDrawingSurface(
            size,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        let drawing: ICompositionDrawingSurfaceInterop = surface.cast()?;
        unsafe {
            let mut offset = POINT::default();
            let context: ID2D1DeviceContext = drawing.BeginDraw(None, &mut offset)?;
            let result: Result<()> = (|| {
                context.SetTransform(&Matrix3x2::translation(offset.x as f32, offset.y as f32));
                context.Clear(Some(&D2D1_COLOR_F::default()));
                let bitmap = context.CreateBitmap(
                    D2D_SIZE_U { width: picture.width, height: picture.height },
                    Some(picture.pixels.as_ptr().cast()),
                    picture.width * 4,
                    &D2D1_BITMAP_PROPERTIES1 {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                        },
                        dpiX: 96.0,
                        dpiY: 96.0,
                        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                        colorContext: ManuallyDrop::new(None),
                    },
                )?;
                let whole = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: picture.width as f32,
                    bottom: picture.height as f32,
                };
                context.DrawBitmap(
                    &bitmap,
                    Some(&whole),
                    1.0,
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    None,
                    None,
                );
                Ok(())
            })();
            drawing.EndDraw()?;
            result?;
        }
        Ok(surface)
    }

    /// A plain rounded box.
    fn block(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        color: Color,
    ) -> Result<SpriteVisual> {
        let block = self.compositor.CreateSpriteVisual()?;
        block.SetOffset(Vector3 { x: x, y: y, z: 0.0 })?;
        block.SetSize(Vector2 { x: width, y: height })?;
        block.SetBrush(&self.compositor.CreateColorBrushWithColor(color)?)?;
        if radius > 0.0 {
            self.round(&block.cast()?, width, height, radius)?;
        }
        Ok(block)
    }

    fn round(&self, visual: &Visual, width: f32, height: f32, radius: f32) -> Result<()> {
        let shape = self.compositor.CreateRoundedRectangleGeometry()?;
        shape.SetSize(Vector2 { x: width, y: height })?;
        shape.SetCornerRadius(Vector2 { x: radius, y: radius })?;
        visual.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&shape)?)
    }

    pub fn draw(&mut self, items: &[Item], layout: &Layout) -> Result<()> {
        let (width, height) = (layout.width() as f32, layout.height() as f32);
        let wanted = |launch: &String, size: i32| {
            size == layout.icon && items.iter().any(|item| &item.launch == launch)
        };
        self.icons.retain(|(launch, size), _| wanted(launch, *size));
        for item in items {
            let key = (item.launch.clone(), layout.icon);
            if !self.icons.contains_key(&key)
                && let Some(picture) = apps::icon(&item.launch, layout.icon)
            {
                let surface = self.surface(&picture)?;
                self.icons.insert(key, surface);
            }
        }

        let children = self.root.Children()?;
        children.RemoveAll()?;
        self.hoverable.clear();
        self.root.SetSize(Vector2 { x: width, y: height })?;
        self.round(&self.root.cast()?, width, height, layout.radius as f32)?;

        let backdrop = self.compositor.CreateSpriteVisual()?;
        backdrop.SetSize(Vector2 { x: width, y: height })?;
        backdrop.SetBrush(&self.compositor.CreateHostBackdropBrush()?)?;
        children.InsertAtTop(&backdrop)?;
        let tint = Color { A: 110, R: 22, G: 22, B: 28 };
        children.InsertAtTop(&self.block(0.0, 0.0, width, height, 0.0, tint)?)?;
        children.InsertAtTop(&self.block(0.0, 0.0, width, 1.0, 0.0, white(46))?)?;

        let (cell, icon, edge) = (layout.cell as f32, layout.icon as f32, layout.edge as f32);
        if let Some(x) = layout.divider_x() {
            let tall = icon * 0.8;
            children.InsertAtTop(&self.block(
                x as f32,
                (height - tall) / 2.0,
                1.0,
                tall,
                0.0,
                white(60),
            )?)?;
        }
        for (index, item) in items.iter().enumerate() {
            let left = layout.cell_left(index) as f32;
            if item.active {
                let round = (layout.radius as f32 - edge).max(4.0);
                children.InsertAtTop(&self.block(left, edge, cell, cell, round, white(34))?)?;
            }
            let picture = self.compositor.CreateSpriteVisual()?;
            let inset = (cell - icon) / 2.0;
            picture.SetOffset(Vector3 { x: left + inset, y: edge + inset, z: 0.0 })?;
            picture.SetSize(Vector2 { x: icon, y: icon })?;
            picture.SetCenterPoint(Vector3 { x: icon / 2.0, y: icon / 2.0, z: 0.0 })?;
            match self.icons.get(&(item.launch.clone(), layout.icon)) {
                Some(surface) => {
                    picture.SetBrush(&self.compositor.CreateSurfaceBrushWithSurface(surface)?)?;
                }
                None => {
                    picture.SetBrush(&self.compositor.CreateColorBrushWithColor(white(70))?)?;
                    self.round(&picture.cast()?, icon, icon, icon / 4.0)?;
                }
            }
            children.InsertAtTop(&picture)?;
            self.hoverable.push(picture.cast()?);

            if !item.windows.is_empty() {
                let dot = (icon / 9.0).round().max(3.0);
                let wide = if item.active { dot * 3.5 } else { dot };
                let x = left + (cell - wide) / 2.0;
                let y = height - edge / 2.0 - dot / 2.0 - 1.0;
                let color = white(if item.active { 235 } else { 150 });
                children.InsertAtTop(&self.block(x, y, wide, dot, dot / 2.0, color)?)?;
            }
        }
        Ok(())
    }

    fn scale(&self, index: usize, to: f32) -> Result<()> {
        let Some(icon) = self.hoverable.get(index) else { return Ok(()) };
        let animation = self.compositor.CreateVector3KeyFrameAnimation()?;
        animation.InsertKeyFrame(1.0, Vector3 { x: to, y: to, z: 1.0 })?;
        animation.SetDuration(Duration::from_millis(120).try_into()?)?;
        icon.StartAnimation(h!("Scale"), &animation)
    }

    pub fn hover(&self, index: usize, on: bool) {
        let _ = self.scale(index, if on { HOVER } else { 1.0 });
    }

    pub fn press(&self, index: usize) {
        let _ = self.scale(index, PRESSED);
    }
}
