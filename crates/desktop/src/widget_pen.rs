//! Draws what `cd_core::widget::solve` worked out, and measures text for it.

use std::cell::RefCell;
use std::collections::HashMap;

use cd_core::widget::{
    Align, Command, Draw, Font, ICON_SIZE, Ink, Measure, Picture, Rect, Rgba, Step, TextSize, icon,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_BRUSH_PROPERTIES,
    D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_EXTEND_MODE_CLAMP,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_LINE_JOIN_ROUND, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, ID2D1DeviceContext, ID2D1Factory, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
    IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{HSTRING, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::apps;
use crate::pen::{Fonts, Pen};

/// As good as endless for one line of text.
const WIDE: f32 = 100_000.0;
const SUN: Rgba = Rgba::new(255, 207, 74);
const WATER: Rgba = Rgba::new(108, 190, 255);

fn lay_out(fonts: &Fonts, text: &str, font: &Font, width: f32, height: f32) -> Result<IDWriteTextLayout> {
    thread_local! {
        /// Finding the right size asks for many sizes in a row, so these are kept for a while.
        static FORMATS: RefCell<HashMap<(String, u32, u16), IDWriteTextFormat>> = RefCell::default();
    }
    let key = (font.family.clone(), font.size.to_bits(), font.weight);
    let format = FORMATS.with_borrow(|formats| formats.get(&key).cloned());
    let format = match format {
        Some(format) => format,
        None => {
            let format = unsafe {
                fonts.factory.CreateTextFormat(
                    &HSTRING::from(&font.family),
                    None,
                    DWRITE_FONT_WEIGHT(font.weight.into()),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    font.size,
                    w!(""),
                )
            }?;
            FORMATS.with_borrow_mut(|formats| {
                if formats.len() > 200 {
                    formats.clear();
                }
                formats.insert(key, format.clone());
            });
            format
        }
    };
    let text: Vec<u16> = text.encode_utf16().collect();
    unsafe { fonts.factory.CreateTextLayout(&text, &format, width, height) }
}

impl Measure for Fonts {
    fn measure(&self, text: &str, font: &Font, width: f32) -> TextSize {
        let measure = || -> Result<TextSize> {
            let layout = lay_out(self, text, font, width.min(WIDE), WIDE)?;
            let wrap =
                if width.is_finite() { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP };
            let mut size = DWRITE_TEXT_METRICS::default();
            unsafe {
                layout.SetWordWrapping(wrap)?;
                layout.GetMetrics(&mut size)?;
            }
            Ok(TextSize { width: size.width, height: size.height, lines: size.lineCount as usize })
        };
        measure().unwrap_or_default()
    }
}

fn color(color: Rgba, opacity: f32) -> D2D1_COLOR_F {
    let part = |value: u8| f32::from(value) / 255.0;
    D2D1_COLOR_F {
        r: part(color.red),
        g: part(color.green),
        b: part(color.blue),
        a: part(color.alpha) * opacity,
    }
}

fn area(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: rect.x, top: rect.y, right: rect.right(), bottom: rect.bottom() }
}

fn grown(rect: Rect, by: f32) -> Rect {
    Rect::new(rect.x - by, rect.y - by, (rect.width + by * 2.0).max(0.0), (rect.height + by * 2.0).max(0.0))
}

struct Canvas<'a> {
    context: &'a ID2D1DeviceContext,
    fonts: &'a Fonts,
    brush: ID2D1SolidColorBrush,
    factory: ID2D1Factory,
    /// Lines with round ends and corners.
    round: ID2D1StrokeStyle,
}

/// Gives the pixels of a picture, if they are there already. The shorter side should be this long.
pub type FindPicture<'a> = &'a dyn Fn(&Picture, f32) -> Option<std::rc::Rc<apps::Picture>>;

/// Draws everything except moving bars, which are not part of the picture.
pub fn draw(pen: &Pen<'_>, fonts: &Fonts, commands: &[Command], find: FindPicture<'_>) -> Result<()> {
    let context = pen.context();
    let canvas = unsafe {
        let factory = context.GetFactory()?;
        let lines = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            ..Default::default()
        };
        Canvas {
            context,
            fonts,
            brush: context.CreateSolidColorBrush(&color(SUN, 1.0), None)?,
            round: factory.CreateStrokeStyle(&lines, None)?,
            factory,
        }
    };
    let mut base = Matrix3x2::identity();
    unsafe { context.GetTransform(&mut base) };
    for command in commands {
        let [m11, m12, m21, m22, m31, m32] = command.transform.0;
        unsafe { context.SetTransform(&(Matrix3x2 { m11, m12, m21, m22, m31, m32 } * base)) };
        canvas.command(command, find)?;
    }
    unsafe { context.SetTransform(&base) };
    Ok(())
}

impl Canvas<'_> {
    fn paint(&self, paint: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&paint) };
        &self.brush
    }

    fn fill(&self, rect: Rect, radius: f32, paint: D2D1_COLOR_F) {
        let shape = D2D1_ROUNDED_RECT { rect: area(rect), radiusX: radius, radiusY: radius };
        unsafe { self.context.FillRoundedRectangle(&shape, self.paint(paint)) };
    }

    fn command(&self, command: &Command, find: FindPicture<'_>) -> Result<()> {
        let opacity = command.opacity;
        match &command.draw {
            Draw::Shadow { rect, radius, blur, color: shade } => {
                /// Enough thin layers on top of each other look like one soft shadow.
                const LAYERS: usize = 14;
                let all = color(*shade, opacity);
                let alpha = 1.0 - (1.0 - all.a).powf(1.0 / LAYERS as f32);
                let below = Rect { y: rect.y + blur * 0.35, ..*rect };
                for layer in 0..LAYERS {
                    // Denser in the middle, as with a real blur.
                    let at = (layer as f32 + 0.5) / LAYERS as f32 * 2.0 - 1.0;
                    let by = blur * at * at.abs().sqrt();
                    self.fill(grown(below, by), (radius + by).max(0.0), D2D1_COLOR_F { a: alpha, ..all });
                }
            }
            // One piece of glass is real. Anything else is a tinted area on it.
            Draw::Glass { rect, radius, tint } => self.fill(*rect, *radius, color(*tint, opacity)),
            Draw::Fill { rect, radius, color: paint } => self.fill(*rect, *radius, color(*paint, opacity)),
            Draw::Border { rect, radius, width, color: paint } => {
                let middle = grown(*rect, -width / 2.0);
                let radius = (radius - width / 2.0).max(0.0);
                let shape = D2D1_ROUNDED_RECT { rect: area(middle), radiusX: radius, radiusY: radius };
                let brush = self.paint(color(*paint, opacity));
                unsafe { self.context.DrawRoundedRectangle(&shape, brush, *width, None) };
            }
            Draw::Text { rect, text, font, color: paint, align, lines, cut } => {
                self.text(*rect, text, font, color(*paint, opacity), *align, *lines, *cut)?;
            }
            Draw::Image { rect, radius, image, whole } => match find(image, rect.width.max(rect.height)) {
                Some(picture) => self.picture(&picture, *rect, *radius, *whole, opacity)?,
                None => self.fill(*rect, *radius, color(Rgba::new(128, 132, 140), 0.25 * opacity)),
            },
            Draw::Icon { rect, name, color: paint } => self.icon(*rect, name, *paint, opacity)?,
            Draw::Meter { .. } => {}
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments)]
    fn text(
        &self,
        rect: Rect,
        text: &str,
        font: &Font,
        paint: D2D1_COLOR_F,
        align: Align,
        lines: usize,
        cut: bool,
    ) -> Result<()> {
        // A hair wider, so that rounding never breaks a line that was measured to fit.
        let slack = if cut { 0.0 } else { 2.0 };
        let layout = lay_out(self.fonts, text, font, rect.width + slack, rect.height + slack)?;
        let (side, shift) = match align {
            Align::Center => (DWRITE_TEXT_ALIGNMENT_CENTER, slack / 2.0),
            Align::End => (DWRITE_TEXT_ALIGNMENT_TRAILING, slack),
            _ => (DWRITE_TEXT_ALIGNMENT_LEADING, 0.0),
        };
        unsafe {
            layout.SetTextAlignment(side)?;
            layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            layout.SetWordWrapping(if lines > 1 {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            })?;
            if cut {
                let dots = self.fonts.factory.CreateEllipsisTrimmingSign(&layout)?;
                let granularity = DWRITE_TRIMMING_GRANULARITY_CHARACTER;
                layout.SetTrimming(&DWRITE_TRIMMING { granularity, ..Default::default() }, &dots)?;
            }
            let place = Vector2 { x: rect.x - shift, y: rect.y };
            let options = D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
            self.context.DrawTextLayout(place, &layout, self.paint(paint), options);
        }
        Ok(())
    }

    fn icon(&self, rect: Rect, name: &str, paint: Rgba, opacity: f32) -> Result<()> {
        let size = rect.width / ICON_SIZE;
        let at = |[x, y]: [f32; 2]| Vector2 { x: rect.x + x * size, y: rect.y + y * size };
        for shape in icon(name) {
            let ink = match shape.ink {
                Ink::Main => paint,
                Ink::Sun => SUN,
                Ink::Water => WATER,
            };
            let brush = self.paint(color(ink, opacity));
            unsafe {
                let path = self.factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                let mut open = false;
                for step in &shape.steps {
                    match *step {
                        Step::Move(to) => {
                            if open {
                                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                            }
                            sink.BeginFigure(at(to), D2D1_FIGURE_BEGIN_FILLED);
                            open = true;
                        }
                        Step::Line(to) if open => sink.AddLine(at(to)),
                        Step::Curve([a, b, c, d, e, f]) if open => sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: at([a, b]),
                            point2: at([c, d]),
                            point3: at([e, f]),
                        }),
                        Step::Close if open => {
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                            open = false;
                        }
                        _ => {}
                    }
                }
                if open {
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                sink.Close()?;
                match shape.line {
                    Some(thick) => self.context.DrawGeometry(&path, brush, thick * size, &self.round),
                    None => self.context.FillGeometry(&path, brush, None),
                }
            }
        }
        Ok(())
    }

    fn picture(
        &self,
        picture: &apps::Picture,
        rect: Rect,
        radius: f32,
        whole: bool,
        opacity: f32,
    ) -> Result<()> {
        let (width, height) = (picture.width as f32, picture.height as f32);
        let (across, down) = (rect.width / width, rect.height / height);
        let stretch = if whole { across.min(down) } else { across.max(down) };
        let (x, y) = rect.center();
        let place = Rect::new(
            x - width * stretch / 2.0,
            y - height * stretch / 2.0,
            width * stretch,
            height * stretch,
        );
        let about = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        unsafe {
            let bitmap = self.context.CreateBitmap(
                D2D_SIZE_U { width: picture.width, height: picture.height },
                Some(picture.pixels.as_ptr().cast()),
                picture.width * 4,
                &about,
            )?;
            let brush = self.context.CreateBitmapBrush(
                &bitmap,
                Some(&D2D1_BITMAP_BRUSH_PROPERTIES1 {
                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                    interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                }),
                Some(&D2D1_BRUSH_PROPERTIES {
                    opacity,
                    transform: Matrix3x2::scale(stretch, stretch) * Matrix3x2::translation(place.x, place.y),
                }),
            )?;
            let seen = if whole { place } else { rect };
            let shape = D2D1_ROUNDED_RECT { rect: area(seen), radiusX: radius, radiusY: radius };
            self.context.FillRoundedRectangle(&shape, &brush);
        }
        Ok(())
    }
}
