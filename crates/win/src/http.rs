//! Downloads over HTTPS, using the web client that is part of Windows. Nothing else can be
//! fetched: a plain `http` address is refused, and so is a redirect to one.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use cd_core::fetch::{Fetch, FetchError};
use windows::Win32::Networking::WinHttp::{
    URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DECOMPRESSION_FLAG_DEFLATE,
    WINHTTP_DECOMPRESSION_FLAG_GZIP, WINHTTP_DISABLE_AUTHENTICATION, WINHTTP_DISABLE_COOKIES,
    WINHTTP_FLAG_SECURE, WINHTTP_INTERNET_SCHEME_HTTPS, WINHTTP_OPTION_DECOMPRESSION,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_RETRY_AFTER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen,
    WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts,
};
use windows::core::{Error, HSTRING, PCWSTR, PWSTR, w};

/// The Weather Service asks every app to say who it is and where to reach its makers.
const USER_AGENT: &str = concat!(
    "CustomDesktop/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/DirtyDan8525/custom-desktop)"
);
const CONNECT_MS: i32 = 10_000;
const ANSWER_MS: i32 = 15_000;
/// For the whole download, however slowly it trickles in.
const LONGEST: Duration = Duration::from_secs(45);
const DEFAULT_LIMIT: usize = 8 * 1024 * 1024;

/// Closes itself. Windows allows using and closing these handles from any thread.
struct Handle(*mut c_void);

unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, FetchError> {
        if raw.is_null() { Err(offline(Error::from_thread())) } else { Ok(Self(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn offline(error: Error) -> FetchError {
    // The messages for these codes are not in the usual place, so only the number is useful.
    FetchError::Offline(format!("code {}", error.code().0 & 0xFFFF))
}

fn step(at: &str, error: Error) -> FetchError {
    FetchError::Offline(format!("{at}: {:#x}", error.code().0))
}

/// Keep one for as long as the app runs, so that connections can be used again.
pub struct Http {
    session: Handle,
    limit: usize,
}

impl Http {
    pub fn new() -> Result<Self, FetchError> {
        Self::with_limit(DEFAULT_LIMIT)
    }

    /// `limit` is the biggest answer to accept, in bytes, after unpacking.
    pub fn with_limit(limit: usize) -> Result<Self, FetchError> {
        Self::with(limit, WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE)
    }

    pub fn with(limit: usize, unpack: u32) -> Result<Self, FetchError> {
        let agent = HSTRING::from(USER_AGENT);
        let proxy = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = unsafe { WinHttpOpen(&agent, proxy, PCWSTR::null(), PCWSTR::null(), 0) };
        let session = Handle::new(session)?;
        unsafe { WinHttpSetTimeouts(session.0, CONNECT_MS, CONNECT_MS, ANSWER_MS, ANSWER_MS) }
            .map_err(offline)?;
        // Makes answers many times smaller. Without it everything still works.
        let _ = set(&session, WINHTTP_OPTION_DECOMPRESSION, unpack);
        Ok(Self { session, limit })
    }
}

fn set(handle: &Handle, option: u32, value: u32) -> windows::core::Result<()> {
    unsafe { WinHttpSetOption(Some(handle.0.cast_const()), option, Some(&value.to_ne_bytes())) }
}

/// Splits an address into server, port and the rest. Refuses anything but `https`.
fn split(url: &str) -> Result<(HSTRING, u16, HSTRING), FetchError> {
    let refused = || FetchError::Bad("only plain https addresses are allowed".into());
    // A fragment is for the browser and is never sent.
    let wide: Vec<u16> = url.split('#').next().unwrap_or_default().encode_utf16().collect();
    // Asking for lengths without giving buffers makes Windows point into `wide`.
    let mut parts = URL_COMPONENTS {
        dwStructSize: size_of::<URL_COMPONENTS>() as u32,
        dwSchemeLength: u32::MAX,
        dwHostNameLength: u32::MAX,
        dwUserNameLength: u32::MAX,
        dwPasswordLength: u32::MAX,
        dwUrlPathLength: u32::MAX,
        dwExtraInfoLength: u32::MAX,
        ..Default::default()
    };
    if wide.is_empty() {
        return Err(refused());
    }
    unsafe { WinHttpCrackUrl(&wide, 0, &mut parts) }.map_err(|_| refused())?;
    let text = |start: PWSTR, length: u32| {
        if start.is_null() {
            return String::new();
        }
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(start.0, length as usize) })
    };
    let host = text(parts.lpszHostName, parts.dwHostNameLength);
    if parts.nScheme != WINHTTP_INTERNET_SCHEME_HTTPS || host.is_empty() || parts.dwUserNameLength > 0 {
        return Err(refused());
    }
    let mut path = text(parts.lpszUrlPath, parts.dwUrlPathLength);
    path += &text(parts.lpszExtraInfo, parts.dwExtraInfoLength);
    if !path.starts_with('/') {
        path.insert(0, '/');
    }
    Ok((HSTRING::from(host), parts.nPort, HSTRING::from(path)))
}

/// A header that holds a number. `None` if it is missing or something else, such as a date.
fn number(request: &Handle, header: u32) -> Option<u32> {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            header | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut value).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
    }
    .ok()?;
    Some(value)
}

impl Fetch for Http {
    fn get(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        let started = Instant::now();
        let (host, port, path) = split(url)?;
        let connection = Handle::new(unsafe { WinHttpConnect(self.session.0, &host, port, 0) })?;
        let request = Handle::new(unsafe {
            WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                &path,
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        })?;
        // Never sign in anywhere by itself with the Windows account, and never keep cookies.
        set(
            &request,
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES,
        )
        .map_err(offline)?;
        unsafe {
            WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|e| step("send", e))?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|e| step("receive", e))?;
        }

        let mut raw = vec![0u16; 4096];
        let mut size = 8192u32;
        // 22 is WINHTTP_QUERY_RAW_HEADERS_CRLF
        let _ = unsafe {
            WinHttpQueryHeaders(
                request.0,
                22,
                PCWSTR::null(),
                Some(raw.as_mut_ptr().cast()),
                &mut size,
                std::ptr::null_mut(),
            )
        };
        println!("{}", String::from_utf16_lossy(&raw[..size as usize / 2]));
        let code = number(&request, WINHTTP_QUERY_STATUS_CODE).unwrap_or(0) as u16;
        if code != 200 {
            return Err(FetchError::Status {
                code,
                retry_after: number(&request, WINHTTP_QUERY_RETRY_AFTER),
            });
        }

        let mut body = Vec::new();
        let mut chunk = vec![0u8; 32 * 1024];
        loop {
            let mut got = 0;
            unsafe {
                WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut got)
                    .map_err(|e| step(&format!("read after {}", body.len()), e))?;
            }
            if got == 0 {
                return Ok(body);
            }
            if body.len() + got as usize > self.limit {
                return Err(FetchError::TooBig);
            }
            if started.elapsed() > LONGEST {
                return Err(FetchError::Offline("too slow".into()));
            }
            body.extend_from_slice(&chunk[..got as usize]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_an_address() {
        let (host, port, path) = split("https://example.com/a/b?c=d%20e#top").unwrap();
        assert_eq!((host.to_string_lossy().as_str(), port), ("example.com", 443));
        assert_eq!(path.to_string_lossy(), "/a/b?c=d%20e");
        let (_, port, path) = split("https://example.com:8443").unwrap();
        assert_eq!((port, path.to_string_lossy().as_str()), (8443, "/"));
    }

    #[test]
    fn refuses_everything_but_https() {
        let http = Http::new().unwrap();
        for url in ["http://example.com/", "file:///c:/x", "example.com", "", "https://me:pw@example.com/"] {
            assert!(matches!(http.get(url), Err(FetchError::Bad(_))), "{url}");
        }
    }

    #[test]
    fn a_server_that_is_not_there_counts_as_offline() {
        let http = Http::new().unwrap();
        assert!(matches!(http.get("https://127.0.0.1:9/"), Err(FetchError::Offline(_))));
    }
}
