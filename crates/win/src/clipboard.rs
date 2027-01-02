//! Listens to what is copied, for the clipboard history, and puts something back on the clipboard.
//! Only run it when the setting is on. Nothing here writes to disk or to the log what was copied.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{JoinHandle, sleep};
use std::time::Duration;

use cd_core::clipboard::{Content, MARKERS, MAY_KEEP, Picture, allowed, bitmap};
use cd_core::private::Private;
use windows::Win32::Foundation::{E_FAIL, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{HBITMAP, HPALETTE};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource,
    IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache, WICBitmapIgnoreAlpha,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, STREAM_SEEK_SET,
};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, RemoveClipboardFormatListener,
    SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_BITMAP, CF_DIB, CF_UNICODETEXT};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG, PostMessageW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLIPBOARDUPDATE,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

/// Something is waiting in the channel.
const JOB: u32 = WM_APP;
/// Bigger pictures than three 4K screens next to each other are not kept.
const MOST_PIXELS: u64 = 30_000_000;

enum Job {
    Put(Content),
    Stop,
}

/// Listens until dropped.
pub struct Clipboard {
    /// A hidden window, as a number because it belongs to the other thread.
    window: isize,
    jobs: Sender<Job>,
    thread: Option<JoinHandle<()>>,
}

impl Clipboard {
    /// `copied` runs on its own thread for everything new that may be kept. Texts and pictures
    /// over `largest` bytes are left out. What is on the clipboard already is not told.
    pub fn listen(largest: usize, copied: impl FnMut(Content) + Send + 'static) -> Result<Self> {
        let (jobs, inbox) = channel();
        let (ready, started) = channel();
        let thread = std::thread::Builder::new().name("clipboard".into()).spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            match Listener::start(largest) {
                Ok(listener) => {
                    let _ = ready.send(Ok(listener.window.0 as isize));
                    listener.run(&inbox, copied);
                }
                Err(error) => drop(ready.send(Err(error))),
            }
        })?;
        let window = started.recv().unwrap_or_else(|_| Err(E_FAIL.into()))?;
        Ok(Self { window, jobs, thread: Some(thread) })
    }

    /// Ready to paste a moment later. It is then told as copied too, which moves it to the front.
    pub fn put(&self, content: Content) {
        self.send(Job::Put(content));
    }

    fn send(&self, job: Job) -> bool {
        self.jobs.send(job).is_ok()
            && unsafe { PostMessageW(Some(HWND(self.window as _)), JOB, WPARAM(0), LPARAM(0)) }.is_ok()
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // Not waited for: it may just be reading from a program that hangs. It tells nothing new.
        self.send(Job::Stop);
        drop(self.thread.take());
    }
}

struct Listener {
    window: HWND,
    largest: usize,
    markers: [u32; 2],
    may_keep: u32,
    png: u32,
    pictures: IWICImagingFactory,
}

impl Listener {
    fn start(largest: usize) -> Result<Self> {
        let format = |name: &str| unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) };
        unsafe {
            let pictures = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            // One of Windows' own classes, because this window only has to exist.
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )?;
            let listener = Self {
                window,
                largest,
                markers: MARKERS.map(format),
                may_keep: format(MAY_KEEP),
                png: format("PNG"),
                pictures,
            };
            AddClipboardFormatListener(window)?;
            Ok(listener)
        }
    }

    fn run(&self, inbox: &Receiver<Job>, mut copied: impl FnMut(Content)) {
        let mut message = MSG::default();
        let mut seen = unsafe { GetClipboardSequenceNumber() };
        // Both messages are posted, so they arrive here and not in the window.
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
            match message.message {
                JOB => match inbox.try_recv() {
                    Ok(Job::Put(content)) => {
                        if let Err(error) = self.put(&content) {
                            log::warn!("could not put something back on the clipboard: {error}");
                        }
                    }
                    Ok(Job::Stop) => return,
                    Err(_) => {}
                },
                WM_CLIPBOARDUPDATE => {
                    let now = unsafe { GetClipboardSequenceNumber() };
                    if now == seen {
                        continue;
                    }
                    match self.read() {
                        Ok(content) => content.into_iter().for_each(&mut copied),
                        Err(error) => log::warn!("could not read what was copied: {error}"),
                    }
                    seen = now;
                }
                _ => drop(unsafe { DispatchMessageW(&message) }),
            }
        }
    }

    /// `None` when there is nothing for us, or when it may not be kept.
    fn read(&self) -> Result<Option<Content>> {
        let has = |format: u32| unsafe { IsClipboardFormatAvailable(format) }.is_ok();
        let open = Open::new(self.window)?;
        let may_keep = has(self.may_keep).then(|| {
            let value = open.bytes(self.may_keep, 64).and_then(|bytes| bytes.first_chunk().copied());
            value.map_or(0, u32::from_le_bytes)
        });
        // Looked at while it is open, so nothing else can be copied in between.
        if !allowed(self.markers.into_iter().any(has), may_keep) {
            return Ok(None);
        }
        // Some programs add a picture of the text. The text is more useful then.
        if has(CF_UNICODETEXT.0.into()) {
            let bytes = open.bytes(CF_UNICODETEXT.0.into(), self.largest.saturating_mul(2));
            return Ok(bytes.map(|bytes| Content::Text(text(&bytes))));
        }
        if has(self.png)
            && let Some(picture) = open.bytes(self.png, self.largest).and_then(|png| Picture::new(&png))
        {
            return Ok(Some(Content::Picture(picture)));
        }
        if !has(CF_BITMAP.0.into()) {
            return Ok(None);
        }
        let pixels = unsafe {
            let bitmap = HBITMAP(GetClipboardData(CF_BITMAP.0.into())?.0);
            // The older kind of picture often has nonsense where transparency would be.
            let bitmap =
                self.pictures.CreateBitmapFromHBITMAP(bitmap, HPALETTE::default(), WICBitmapIgnoreAlpha)?;
            self.pixels(&bitmap.into())?
        };
        // Making a PNG takes a while, and nobody else can copy or paste as long as it is open.
        drop(open);
        let Some(pixels) = pixels else { return Ok(None) };
        let picture = self.encode(&pixels)?;
        Ok(Some(picture).filter(|picture| picture.png.len() <= self.largest).map(Content::Picture))
    }

    fn put(&self, content: &Content) -> Result<()> {
        let formats: Vec<(u32, Vec<u8>)> = match content {
            Content::Text(text) => {
                let units = text.0.encode_utf16().chain([0]);
                vec![(CF_UNICODETEXT.0.into(), units.flat_map(u16::to_le_bytes).collect())]
            }
            Content::Picture(picture) => {
                let mut formats = vec![(self.png, picture.png.to_vec())];
                if let Some(pixels) = self.decode(picture)? {
                    formats.push((CF_DIB.0.into(), bitmap(pixels.width, pixels.height, &pixels.bgra)));
                }
                formats
            }
        };
        let _open = Open::new(self.window)?;
        unsafe { EmptyClipboard() }?;
        formats.into_iter().try_for_each(|(format, bytes)| give(format, &bytes))
    }

    /// `None` for a picture that is too big.
    fn pixels(&self, picture: &IWICBitmapSource) -> Result<Option<Pixels>> {
        let (mut width, mut height) = (0, 0);
        unsafe {
            picture.GetSize(&mut width, &mut height)?;
            if u64::from(width) * u64::from(height) > MOST_PIXELS {
                return Ok(None);
            }
            let same = self.pictures.CreateFormatConverter()?;
            let (format, dither) = (&GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone);
            same.Initialize(picture, format, dither, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let mut bgra = vec![0; width as usize * height as usize * 4];
            same.CopyPixels(std::ptr::null(), width * 4, &mut bgra)?;
            Ok(Some(Pixels { width, height, bgra }))
        }
    }

    fn decode(&self, picture: &Picture) -> Result<Option<Pixels>> {
        unsafe {
            let stream = SHCreateMemStream(Some(&picture.png)).ok_or(E_FAIL)?;
            let decoder = self.pictures.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            self.pixels(&decoder.GetFrame(0)?.into())
        }
    }

    fn encode(&self, pixels: &Pixels) -> Result<Picture> {
        let Pixels { width, height, bgra } = pixels;
        unsafe {
            let stream = SHCreateMemStream(None).ok_or(E_FAIL)?;
            let encoder = self.pictures.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let (mut frame, mut format) = (None, GUID_WICPixelFormat32bppBGRA);
            encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.ok_or(E_FAIL)?;
            frame.Initialize(None)?;
            frame.SetSize(*width, *height)?;
            frame.SetPixelFormat(&mut format)?;
            frame.WritePixels(*height, width * 4, bgra)?;
            frame.Commit()?;
            encoder.Commit()?;
            let mut length = 0;
            stream.Seek(0, windows::Win32::System::Com::STREAM_SEEK_END, Some(&mut length))?;
            stream.Seek(0, STREAM_SEEK_SET, None)?;
            let mut png = vec![0; length as usize];
            let mut read = 0;
            stream.Read(png.as_mut_ptr().cast(), png.len() as u32, Some(&mut read)).ok()?;
            png.truncate(read as usize);
            Picture::new(&png).ok_or_else(|| E_FAIL.into())
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveClipboardFormatListener(self.window);
            let _ = DestroyWindow(self.window);
        }
    }
}

/// The top row first, and 4 bytes for each pixel.
struct Pixels {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

/// Nobody else can use the clipboard before this is dropped.
struct Open;

impl Open {
    fn new(window: HWND) -> Result<Self> {
        // Another program may have it open for a moment, often because of the same news.
        for _ in 0..20 {
            if unsafe { OpenClipboard(Some(window)) }.is_ok() {
                return Ok(Self);
            }
            sleep(Duration::from_millis(25));
        }
        unsafe { OpenClipboard(Some(window)) }.map(|()| Self)
    }

    /// `None` when it is bigger than `most`, or not there after all.
    fn bytes(&self, format: u32, most: usize) -> Option<Vec<u8>> {
        unsafe {
            // Still belongs to the clipboard. The program that copied may only make it now.
            let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
            let size = GlobalSize(memory);
            let start = GlobalLock(memory).cast::<u8>();
            if start.is_null() {
                return None;
            }
            // Windows rounds sizes up a little.
            let bytes =
                (size <= most.saturating_add(64)).then(|| std::slice::from_raw_parts(start, size).to_vec());
            let _ = GlobalUnlock(memory);
            bytes
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

/// Puts one format on the open clipboard.
fn give(format: u32, bytes: &[u8]) -> Result<()> {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let start = GlobalLock(memory).cast::<u8>();
        let given = if start.is_null() {
            Err(E_FAIL.into())
        } else {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), start, bytes.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(format, Some(HANDLE(memory.0))).map(drop)
        };
        // Otherwise it belongs to the clipboard now.
        if given.is_err() {
            let _ = GlobalFree(Some(memory));
        }
        given
    }
}

/// The memory can be longer than the text, which ends with a zero.
fn text(bytes: &[u8]) -> Private {
    let units: Vec<u16> = bytes.as_chunks().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let end = units.iter().position(|unit| *unit == 0).unwrap_or(units.len());
    Private(String::from_utf16_lossy(&units[..end]))
}
