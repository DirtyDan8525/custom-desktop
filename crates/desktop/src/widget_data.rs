//! Everything that arrives from other threads for the widgets, and what Windows says about how
//! this person writes times and temperatures.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use cd_core::calendar::{self, Calendar, FeedAddress};
use cd_core::fetch::{Fetch, FetchError};
use cd_core::live::Update;
use cd_core::weather::{Place, Units};
use cd_core::widget::secrets::Link;
use cd_win::local_time;
use cd_win::media::Playing;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::{
    GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK, LOCALE_SISO3166CTRYNAME, LOCALE_SSHORTTIME,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::PCWSTR;

pub enum News {
    Weather,
    /// What a search for a place found.
    Places(Result<Vec<Place>, FetchError>),
    Live(Update),
    Media(Option<Playing>),
    Calendars(Vec<Calendar>),
    /// The PC woke up, or the internet is back.
    Woke,
}

/// Hands news to the window thread, from any thread.
#[derive(Clone)]
pub struct Mailbox {
    waiting: Arc<Mutex<Vec<News>>>,
    told: Arc<AtomicBool>,
    window: isize,
    message: u32,
}

impl Mailbox {
    /// `window` gets `message` when there is something new.
    pub fn new(window: HWND, message: u32) -> Self {
        Self { waiting: Arc::default(), told: Arc::default(), window: window.0 as isize, message }
    }

    pub fn put(&self, news: News) {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        if let News::Live(new) = &news {
            // Only the newest of each kind matters.
            waiting.retain(|old| !matches!(old, News::Live(old) if old.source() == new.source()));
        }
        waiting.push(news);
        drop(waiting);
        if !self.told.swap(true, Ordering::AcqRel) {
            let window = Some(HWND(self.window as _));
            let _ = unsafe { PostMessageW(window, self.message, WPARAM(0), LPARAM(0)) };
        }
    }

    pub fn take(&self) -> Vec<News> {
        self.told.store(false, Ordering::Release);
        std::mem::take(&mut *self.waiting.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

fn locale(what: u32) -> String {
    let mut text = [0u16; 80];
    let length = unsafe { GetLocaleInfoEx(PCWSTR::null(), what, Some(&mut text)) };
    String::from_utf16_lossy(&text[..(length.max(1) - 1) as usize])
}

pub fn hour24() -> bool {
    locale(LOCALE_SSHORTTIME).contains('H')
}

/// What is usual in the country that Windows is set to.
pub fn units() -> Units {
    Units::for_country(&locale(LOCALE_SISO3166CTRYNAME))
}

/// 0 is Monday.
pub fn first_weekday() -> u8 {
    locale(LOCALE_IFIRSTDAYOFWEEK).parse().unwrap_or(0) % 7
}

/// Downloads calendars now and then. Stops when dropped.
pub struct Feeds(Sender<Vec<Link>>);

impl Feeds {
    pub fn start(links: Vec<Link>, fetch: Arc<dyn Fetch>, mail: Mailbox) -> std::io::Result<Self> {
        let (send, receive) = channel();
        let _ = send.send(links);
        std::thread::Builder::new()
            .name("calendars".into())
            .spawn(move || keep_reading(&receive, &*fetch, &mail))?;
        Ok(Self(send))
    }

    /// Reads these from now on, and right away.
    pub fn set(&self, links: Vec<Link>) {
        let _ = self.0.send(links);
    }
}

fn keep_reading(orders: &Receiver<Vec<Link>>, fetch: &dyn Fetch, mail: &Mailbox) {
    const PAUSE: Duration = Duration::from_secs(15 * 60);
    /// After a failure, such as no internet yet.
    const RETRY: Duration = Duration::from_secs(60);

    let mut links: Vec<Link> = Vec::new();
    let mut known: Vec<Option<Calendar>> = Vec::new();
    let mut wait = Duration::ZERO;
    loop {
        match orders.recv_timeout(wait) {
            Ok(new) => {
                if new != links {
                    known = new.iter().map(|_| None).collect();
                    links = new;
                }
                // There may be a newer order already.
                wait = Duration::ZERO;
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let mut failed = false;
        let (from, to) = calendar::window(local_time::now() as i64, first_weekday(), &local_time::offset_at);
        for (at, link) in links.iter().enumerate() {
            let Ok(address) = FeedAddress::parse(&link.address.0) else { continue };
            // Errors are described without the address.
            let body = match fetch.get(address.reveal()) {
                Ok(body) => body,
                Err(_) => {
                    log::warn!("calendar {} could not be downloaded", at + 1);
                    failed = true;
                    continue;
                }
            };
            match calendar::read(&body[..], from, to, &local_time::offset_at) {
                Ok(feed) => {
                    log::info!("calendar {} has {} events in the coming weeks", at + 1, feed.events.len());
                    known[at] =
                        Some(Calendar { name: feed.name, color: link.color.clone(), events: feed.events });
                }
                Err(_) => log::warn!("calendar {} is not a calendar that can be read", at + 1),
            }
        }
        let all = known.iter().flatten().map(|calendar| Calendar {
            name: calendar.name.clone(),
            color: calendar.color.clone(),
            events: calendar.events.clone(),
        });
        mail.put(News::Calendars(all.collect()));
        wait = if failed { RETRY } else { PAUSE };
    }
}
