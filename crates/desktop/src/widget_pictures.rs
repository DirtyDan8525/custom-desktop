//! Reads the pictures that widgets show. That can take a while, so it happens on another thread.
//! Only small copies stay in memory, no larger than they are drawn.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::Foundation::{GENERIC_READ, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapDecoder, IWICBitmapFrameDecode,
    IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICBitmapTransformFlipHorizontal, WICBitmapTransformOptions, WICBitmapTransformRotate0,
    WICBitmapTransformRotate90, WICBitmapTransformRotate180, WICBitmapTransformRotate270,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToUInt16};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HSTRING, Result, w};

use crate::apps::Picture;

/// Sizes go up in steps, so that making a widget a little larger does not read the file again.
const STEP: u32 = 128;
const LARGEST: u32 = 2560;

#[derive(Clone)]
enum Source {
    File(String),
    Bytes(Arc<[u8]>),
}

struct Known {
    /// The size it was asked for.
    side: u32,
    /// `None` while it is being read, and when it could not be.
    picture: Option<Rc<Picture>>,
}

type Done = (String, u32, Option<Picture>);

pub struct Pictures {
    known: RefCell<HashMap<String, Known>>,
    /// Pictures that are not files, such as album covers.
    bytes: HashMap<String, Arc<[u8]>>,
    send: Sender<Done>,
    receive: Receiver<Done>,
    /// Gets `message` when there is something new.
    tell: HWND,
    message: u32,
}

impl Pictures {
    pub fn new(tell: HWND, message: u32) -> Self {
        let (send, receive) = channel();
        Self { known: RefCell::default(), bytes: HashMap::new(), send, receive, tell, message }
    }

    /// Makes a picture available under a name.
    pub fn share(&mut self, name: &str, bytes: Arc<[u8]>) {
        self.bytes.insert(name.to_owned(), bytes);
    }

    /// The picture, if it is there. Otherwise it is read, and a message comes when that is done.
    /// Until a larger one is there, the smaller one is given.
    pub fn get(&self, name: &str, side: f32) -> Option<Rc<Picture>> {
        let side = (side.max(1.0) as u32).next_multiple_of(STEP).min(LARGEST);
        let mut known = self.known.borrow_mut();
        let before = known.get(name);
        if let Some(before) = before
            && before.side >= side
        {
            return before.picture.clone();
        }
        let picture = before.and_then(|before| before.picture.clone());
        known.insert(name.to_owned(), Known { side, picture: picture.clone() });
        let source = self
            .bytes
            .get(name)
            .map_or_else(|| Source::File(name.to_owned()), |bytes| Source::Bytes(bytes.clone()));
        self.read(name.to_owned(), source, side);
        picture
    }

    fn read(&self, name: String, source: Source, side: u32) {
        let (send, tell, message) = (self.send.clone(), self.tell.0 as isize, self.message);
        let work = move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let picture = decode(&source, side);
            if let Err(error) = &picture {
                // Without the name: that is private.
                log::warn!("a picture could not be read: {error}");
            }
            let _ = send.send((name, side, picture.ok()));
            let _ = unsafe { PostMessageW(Some(HWND(tell as _)), message, WPARAM(0), LPARAM(0)) };
        };
        if let Err(error) = std::thread::Builder::new().name("widget-picture".into()).spawn(work) {
            log::error!("could not read a picture: {error}");
        }
    }

    /// Takes what was read since the last time. Gives the names.
    pub fn collect(&self) -> BTreeSet<String> {
        let mut known = self.known.borrow_mut();
        let mut names = BTreeSet::new();
        for (name, side, picture) in self.receive.try_iter() {
            if let Some(entry) = known.get_mut(&name)
                && entry.side == side
                && let Some(picture) = picture
            {
                entry.picture = Some(Rc::new(picture));
                names.insert(name);
            }
        }
        names
    }

    /// Forgets every picture that is not in this list.
    pub fn keep(&mut self, names: &BTreeSet<String>) {
        self.known.get_mut().retain(|name, _| names.contains(name));
        self.bytes.retain(|name, _| names.contains(name));
    }
}

/// How a phone was held when it took the picture, from 1 to 8 as cameras write it down.
fn orientation(frame: &IWICBitmapFrameDecode) -> u16 {
    unsafe {
        let Ok(reader) = frame.GetMetadataQueryReader() else { return 1 };
        for place in [w!("/app1/ifd/{ushort=274}"), w!("/ifd/{ushort=274}")] {
            let mut value = Default::default();
            if reader.GetMetadataByName(place, &mut value).is_ok() {
                let found = PropVariantToUInt16(&value);
                let _ = PropVariantClear(&mut value);
                if let Ok(found) = found {
                    return found;
                }
            }
        }
    }
    1
}

fn turn(orientation: u16) -> WICBitmapTransformOptions {
    let flipped = |turn: WICBitmapTransformOptions| {
        WICBitmapTransformOptions(turn.0 | WICBitmapTransformFlipHorizontal.0)
    };
    match orientation {
        2 => WICBitmapTransformFlipHorizontal,
        3 => WICBitmapTransformRotate180,
        4 => flipped(WICBitmapTransformRotate180),
        5 => flipped(WICBitmapTransformRotate270),
        6 => WICBitmapTransformRotate90,
        7 => flipped(WICBitmapTransformRotate90),
        8 => WICBitmapTransformRotate270,
        _ => WICBitmapTransformRotate0,
    }
}

/// Reads a picture so that its shorter side is about `side`.
fn decode(source: &Source, side: u32) -> Result<Picture> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder: IWICBitmapDecoder = match source {
            Source::File(path) => factory.CreateDecoderFromFilename(
                &HSTRING::from(Path::new(path)),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )?,
            Source::Bytes(bytes) => {
                let stream = factory.CreateStream()?;
                stream.InitializeFromMemory(bytes)?;
                factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?
            }
        };
        let frame = decoder.GetFrame(0)?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height)?;
        let shrink = (f64::from(side) / f64::from(width.min(height).max(1)))
            // A very long picture, such as a panorama.
            .min(f64::from(LARGEST) / f64::from(width.max(height).max(1)))
            .min(1.0);
        let fit = |length: u32| ((f64::from(length) * shrink).round() as u32).max(1);

        let small = factory.CreateBitmapScaler()?;
        small.Initialize(&frame, fit(width), fit(height), WICBitmapInterpolationModeFant)?;
        let pixels = factory.CreateFormatConverter()?;
        pixels.Initialize(
            &small,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let upright = factory.CreateBitmapFlipRotator()?;
        // Turning asks for the pixels in a different order, which is slow without a copy.
        let copy = factory
            .CreateBitmapFromSource(&pixels, windows::Win32::Graphics::Imaging::WICBitmapCacheOnLoad)?;
        upright.Initialize(&copy, turn(orientation(&frame)))?;
        upright.GetSize(&mut width, &mut height)?;
        let mut picture = Picture { width, height, pixels: vec![0; (width * height * 4) as usize] };
        upright.CopyPixels(std::ptr::null(), width * 4, &mut picture.pixels)?;
        Ok(picture)
    }
}
