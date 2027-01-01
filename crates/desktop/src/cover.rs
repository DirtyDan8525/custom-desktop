//! Turns the picture of an album, a PNG or JPEG file in memory, into a small square.

use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand, WICRect,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::Result;

use crate::apps::Picture;

/// Cuts off what sticks out if it is not square.
pub fn decode(file: &[u8], size: u32) -> Result<Picture> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(file)?;
        let decoder =
            factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height)?;
        let shrink = f64::from(size) / f64::from(width.min(height).max(1));
        let fit = |length: u32| ((f64::from(length) * shrink).round() as u32).max(size);
        let (wide, tall) = (fit(width), fit(height));

        let small = factory.CreateBitmapScaler()?;
        small.Initialize(&frame, wide, tall, WICBitmapInterpolationModeFant)?;
        let pixels = factory.CreateFormatConverter()?;
        pixels.Initialize(
            &small,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let middle = WICRect {
            X: ((wide - size) / 2) as i32,
            Y: ((tall - size) / 2) as i32,
            Width: size as i32,
            Height: size as i32,
        };
        let mut picture =
            Picture { width: size, height: size, pixels: vec![0; (size * size * 4) as usize] };
        pixels.CopyPixels(&middle, size * 4, &mut picture.pixels)?;
        Ok(picture)
    }
}
