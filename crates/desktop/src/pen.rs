//! Drawing text, icons, boxes and small pictures.

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::ManuallyDrop;

use cd_core::notch_layout::Rect;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_BRUSH_PROPERTIES,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_EXTEND_MODE_CLAMP,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    ID2D1DeviceContext, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat, IDWriteTextLayout,
    IDWriteTypography,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{BOOL, HSTRING, Result, h, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::apps::Picture;

/// Every kind of text there is, so that everything matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Style {
    /// Titles.
    Strong,
    /// Like `Strong`, with digits that are all equally wide, so that nothing shifts as time goes on.
    Clock,
    Normal,
    /// Second lines and numbers.
    Small,
    /// Icons from Windows' own icon font, in this size.
    Icon(u8),
    /// Small colorful pictures, in this size.
    Emoji(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Middle,
    Right,
}

pub struct Fonts {
    pub factory: IDWriteFactory,
    /// For normal and for small text. The newest Windows font has a version drawn for each.
    text: RefCell<[HSTRING; 2]>,
    icons: HSTRING,
    even_digits: IDWriteTypography,
    formats: RefCell<HashMap<(Style, Side), IDWriteTextFormat>>,
}

impl Fonts {
    /// `family` is a font name or `"auto"`.
    pub fn new(family: &str) -> Result<Self> {
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }?;
        let even_digits = unsafe { factory.CreateTypography() }?;
        let feature = DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 };
        unsafe { even_digits.AddFontFeature(feature) }?;
        let mut fonts = Self {
            text: RefCell::default(),
            icons: HSTRING::new(),
            even_digits,
            formats: RefCell::default(),
            factory,
        };
        fonts.icons = fonts.pick("Segoe Fluent Icons", "Segoe MDL2 Assets");
        fonts.choose(family);
        Ok(fonts)
    }

    fn exists(&self, name: &str) -> bool {
        let (mut place, mut exists) = (0, BOOL::default());
        let mut installed: Option<IDWriteFontCollection> = None;
        let looked = unsafe {
            self.factory.GetSystemFontCollection(&mut installed, false).is_ok()
                && installed.is_some_and(|fonts| {
                    fonts.FindFamilyName(&HSTRING::from(name), &mut place, &mut exists).is_ok()
                })
        };
        looked && exists.as_bool()
    }

    /// The new one came with Windows 11, the old one is also on Windows 10.
    fn pick(&self, new: &str, old: &str) -> HSTRING {
        HSTRING::from(if self.exists(new) { new } else { old })
    }

    /// Everything has to be drawn again after this.
    pub fn choose(&self, family: &str) {
        let family = family.trim();
        let own = !["", "auto", "segoe ui variable"].contains(&family.to_lowercase().as_str());
        let found = own && self.exists(family);
        if own && !found {
            log::warn!("the font in the settings is not installed, using the one of Windows");
        }
        self.text.replace(if found {
            [family.into(), family.into()]
        } else {
            ["Segoe UI Variable Text", "Segoe UI Variable Small"].map(|new| self.pick(new, "Segoe UI"))
        });
        self.formats.borrow_mut().clear();
        log::info!("font: {}", self.text.borrow()[0].to_string_lossy());
    }

    /// The font for large words and for normal text.
    pub fn families(&self) -> [String; 2] {
        let text = self.text.borrow()[0].to_string_lossy();
        let large =
            if text == "Segoe UI Variable Text" { "Segoe UI Variable Display".into() } else { text.clone() };
        [large, text]
    }

    fn format(&self, style: Style, side: Side) -> Result<IDWriteTextFormat> {
        if let Some(known) = self.formats.borrow().get(&(style, side)) {
            return Ok(known.clone());
        }
        let [text, small] = &*self.text.borrow();
        let emoji = h!("Segoe UI Emoji");
        let (font, weight, size) = match style {
            Style::Strong | Style::Clock => (text, DWRITE_FONT_WEIGHT_SEMI_BOLD, 13.0),
            Style::Normal => (text, DWRITE_FONT_WEIGHT_NORMAL, 12.5),
            Style::Small => (small, DWRITE_FONT_WEIGHT_NORMAL, 11.5),
            Style::Icon(size) => (&self.icons, DWRITE_FONT_WEIGHT_NORMAL, size.into()),
            Style::Emoji(size) => (emoji, DWRITE_FONT_WEIGHT_NORMAL, size.into()),
        };
        let format = unsafe {
            let format = self.factory.CreateTextFormat(
                font,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            format.SetTextAlignment(match side {
                Side::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Side::Middle => DWRITE_TEXT_ALIGNMENT_CENTER,
                Side::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let dots = self.factory.CreateEllipsisTrimmingSign(&format)?;
            let trim =
                DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
            format.SetTrimming(&trim, &dots)?;
            format
        };
        self.formats.borrow_mut().insert((style, side), format.clone());
        Ok(format)
    }

    fn lay_out(
        &self,
        text: &str,
        style: Style,
        side: Side,
        (width, height): (f32, f32),
    ) -> Result<IDWriteTextLayout> {
        let text: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self.factory.CreateTextLayout(&text, &self.format(style, side)?, width, height)?;
            if style == Style::Clock {
                let all = DWRITE_TEXT_RANGE { startPosition: 0, length: text.len() as u32 };
                layout.SetTypography(&self.even_digits, all)?;
            }
            Ok(layout)
        }
    }

    /// How wide a text is, rounded up so that it always fits.
    pub fn width(&self, text: &str, style: Style) -> f32 {
        let measure = || -> Result<f32> {
            let mut size = DWRITE_TEXT_METRICS::default();
            unsafe { self.lay_out(text, style, Side::Left, (10_000.0, 100.0))?.GetMetrics(&mut size) }?;
            Ok(size.widthIncludingTrailingWhitespace.ceil() + 1.0)
        };
        measure().unwrap_or(0.0)
    }
}

/// White, this strong. Nearly everything we write is white, because the glass is dark.
pub const fn light(strength: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: strength }
}

pub const fn gray(part: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: part, g: part, b: part, a: 1.0 }
}

/// For things on top of something white.
pub const DARK: D2D1_COLOR_F = D2D1_COLOR_F { r: 0.07, g: 0.08, b: 0.11, a: 1.0 };

fn area(rect: &Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: rect.x, top: rect.y, right: rect.x + rect.width, bottom: rect.y + rect.height }
}

pub struct Pen<'a> {
    context: &'a ID2D1DeviceContext,
    fonts: &'a Fonts,
    brush: ID2D1SolidColorBrush,
}

impl<'a> Pen<'a> {
    pub fn new(context: &'a ID2D1DeviceContext, fonts: &'a Fonts) -> Result<Self> {
        unsafe {
            // The colored kind of smoothing needs a solid background.
            context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            Ok(Self { context, fonts, brush: context.CreateSolidColorBrush(&light(1.0), None)? })
        }
    }

    /// For drawing something that the pen does not know.
    pub fn context(&self) -> &ID2D1DeviceContext {
        self.context
    }

    /// One line, in the middle from top to bottom. What does not fit ends in dots.
    pub fn text(&self, text: &str, style: Style, side: Side, rect: &Rect, color: D2D1_COLOR_F) -> Result<()> {
        let size = (rect.width.max(0.0), rect.height.max(0.0));
        let layout = self.fonts.lay_out(text, style, side, size)?;
        let place = Vector2 { x: rect.x, y: rect.y };
        unsafe {
            self.brush.SetColor(&color);
            let how = D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
            self.context.DrawTextLayout(place, &layout, &self.brush, how);
        }
        Ok(())
    }

    pub fn fill(&self, rect: &Rect, radius: f32, color: D2D1_COLOR_F) {
        let shape = D2D1_ROUNDED_RECT { rect: area(rect), radiusX: radius, radiusY: radius };
        unsafe {
            self.brush.SetColor(&color);
            self.context.FillRoundedRectangle(&shape, &self.brush);
        }
    }

    /// Stretches it to fit. `strength` is 1 for solid.
    pub fn picture(&self, picture: &Picture, rect: &Rect, radius: f32, strength: f32) -> Result<()> {
        let place = area(rect);
        let about = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: ManuallyDrop::new(None),
        };
        unsafe {
            let bitmap = self.context.CreateBitmap(
                D2D_SIZE_U { width: picture.width, height: picture.height },
                Some(picture.pixels.as_ptr().cast()),
                picture.width * 4,
                &about,
            )?;
            let smooth = D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC;
            if radius <= 0.0 {
                self.context.DrawBitmap(&bitmap, Some(&place), strength, smooth, None, None);
                return Ok(());
            }
            let stretch =
                Matrix3x2::scale(rect.width / picture.width as f32, rect.height / picture.height as f32);
            let brush = self.context.CreateBitmapBrush(
                &bitmap,
                Some(&D2D1_BITMAP_BRUSH_PROPERTIES1 {
                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                    interpolationMode: smooth,
                }),
                Some(&D2D1_BRUSH_PROPERTIES {
                    opacity: strength,
                    transform: stretch * Matrix3x2::translation(rect.x, rect.y),
                }),
            )?;
            let shape = D2D1_ROUNDED_RECT { rect: place, radiusX: radius, radiusY: radius };
            self.context.FillRoundedRectangle(&shape, &brush);
        }
        Ok(())
    }
}
