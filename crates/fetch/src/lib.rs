//! One HTTPS GET through WinHTTP, with the proxy and the certificates of Windows. No program of
//! explorust carries a TLS library, and `winhttp.dll` is loaded by the first download only.

use std::time::Duration;
#[cfg(any(target_os = "windows", test))]
use std::time::Instant;

/// Why a download failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The server answered with this HTTP status.
    Status(u16),
    /// A WinHTTP call failed with this Windows error code.
    Windows { call: &'static str, code: u32 },
    /// The limit of the whole download passed.
    Timeout,
    /// The body ended before the length the server announced.
    Truncated { received: u64, announced: u64 },
    /// The caller refused the body.
    Body(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Status(status) => write!(f, "the server answered {status}"),
            Self::Windows { call, code } => write!(f, "{call} failed, error {code}"),
            Self::Timeout => f.write_str("no complete answer in time"),
            Self::Truncated { received, announced } => write!(f, "{received} bytes received of {announced}"),
            Self::Body(why) => f.write_str(why),
        }
    }
}

/// Resolving and connecting fail this fast on a network that is not up.
const QUICK: Duration = Duration::from_secs(5);

/// WinHTTP's timeouts (resolve, connect, send, receive) in milliseconds when `left` remains of the
/// limit. Never 0, which means "wait for ever".
fn timeouts(left: Duration) -> [i32; 4] {
    let ms = |d: Duration| d.as_millis().clamp(1, i32::MAX as u128) as i32;
    [ms(left.min(QUICK)), ms(left.min(QUICK)), ms(left), ms(left)]
}

/// Hands the body of `https://<host><path>` to `body` piece by piece, all of it within `limit`.
/// Follows redirections, to HTTPS alone (WinHTTP's own rule).
#[cfg(target_os = "windows")]
pub fn get(host: &str, path: &str, limit: Duration, body: impl FnMut(&[u8]) -> Result<(), String>) -> Result<(), Error> {
    let (host, path) = (host.to_owned(), path.to_owned());
    within(limit, move |end, piece| win::get(&host, &path, end, piece), body)
}

/// Runs `download` on a thread of its own and leaves it behind at the limit: WinHTTP searches the
/// proxy for as long as it likes, whatever its timeouts say.
#[cfg(any(target_os = "windows", test))]
fn within(
    limit: Duration,
    download: impl FnOnce(Instant, &mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), Error> + Send + 'static,
    mut body: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), Error> {
    let end = Instant::now() + limit;
    let (sender, pieces) = std::sync::mpsc::sync_channel(4);
    std::thread::Builder::new()
        .name("download".into())
        .spawn(move || {
            let done = download(end, &mut |piece| sender.send(Ok(Some(piece.to_vec()))).map_err(|_| "nobody waits any more".into()));
            let _ = sender.send(done.map(|()| None));
        })
        .map_err(|e| Error::Windows { call: "CreateThread", code: e.raw_os_error().unwrap_or(0) as u32 })?;
    loop {
        match pieces.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(Ok(Some(piece))) => body(&piece).map_err(Error::Body)?,
            Ok(done) => return done.map(|_| ()),
            Err(_) => return Err(Error::Timeout),
        }
    }
}

#[cfg(target_os = "windows")]
mod win {
    use super::{Error, timeouts};
    use std::ffi::c_void;
    use std::time::Instant;
    use windows::Win32::Foundation::GetLastError;
    use windows::Win32::Networking::WinHttp::{
        ERROR_WINHTTP_TIMEOUT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_CONTENT_LENGTH,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_FLAG_NUMBER64, WINHTTP_QUERY_STATUS_CODE,
    };
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    use windows::core::{BOOL, HSTRING, PCSTR, PCWSTR, w};

    type Raw = *mut c_void;

    macro_rules! api {
        ($($name:ident: fn($($arg:ty),*) -> $ret:ty),* $(,)?) => {
            #[allow(non_snake_case)]
            struct Api { $($name: unsafe extern "system" fn($($arg),*) -> $ret),* }

            impl Api {
                fn load() -> Result<Self, Error> {
                    // SAFETY: the types below are the documented signatures; the DLL stays loaded.
                    unsafe {
                        let dll = LoadLibraryExW(w!("winhttp.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(|_| failed("winhttp.dll"))?;
                        Ok(Self { $($name: std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "system" fn($($arg),*) -> $ret>(
                            GetProcAddress(dll, PCSTR(concat!(stringify!($name), "\0").as_ptr())).ok_or_else(|| failed(stringify!($name)))?,
                        )),* })
                    }
                }
            }
        };
    }

    api! {
        WinHttpOpen: fn(PCWSTR, u32, PCWSTR, PCWSTR, u32) -> Raw,
        WinHttpSetTimeouts: fn(Raw, i32, i32, i32, i32) -> BOOL,
        WinHttpConnect: fn(Raw, PCWSTR, u16, u32) -> Raw,
        WinHttpOpenRequest: fn(Raw, PCWSTR, PCWSTR, PCWSTR, PCWSTR, *const PCWSTR, u32) -> Raw,
        WinHttpSendRequest: fn(Raw, PCWSTR, u32, *const c_void, u32, u32, usize) -> BOOL,
        WinHttpReceiveResponse: fn(Raw, Raw) -> BOOL,
        WinHttpQueryHeaders: fn(Raw, u32, PCWSTR, Raw, *mut u32, *mut u32) -> BOOL,
        WinHttpQueryDataAvailable: fn(Raw, *mut u32) -> BOOL,
        WinHttpReadData: fn(Raw, Raw, u32, *mut u32) -> BOOL,
        WinHttpCloseHandle: fn(Raw) -> BOOL,
    }

    /// The error of the call that just failed on this thread.
    fn failed(call: &'static str) -> Error {
        // SAFETY: reads this thread's last error.
        match unsafe { GetLastError() }.0 {
            ERROR_WINHTTP_TIMEOUT => Error::Timeout,
            code => Error::Windows { call, code },
        }
    }

    struct Handle<'a>(Raw, &'a Api);

    impl<'a> Handle<'a> {
        fn new(raw: Raw, api: &'a Api, call: &'static str) -> Result<Self, Error> {
            if raw.is_null() { Err(failed(call)) } else { Ok(Self(raw, api)) }
        }
    }

    impl Drop for Handle<'_> {
        fn drop(&mut self) {
            // SAFETY: closes the handle this owns.
            let _ = unsafe { (self.1.WinHttpCloseHandle)(self.0) };
        }
    }

    pub fn get(host: &str, path: &str, end: Instant, body: &mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), Error> {
        let api = Api::load()?;
        let ok = |done: BOOL, call: &'static str| if done.as_bool() { Ok(()) } else { Err(failed(call)) };
        // Every call that waits gets what is left of the limit; the proxy search alone outlives it.
        let bound = |handle: &Handle| {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            let [resolve, connect, send, receive] = timeouts(left);
            // SAFETY: a live handle and plain numbers.
            ok(unsafe { (api.WinHttpSetTimeouts)(handle.0, resolve, connect, send, receive) }, "WinHttpSetTimeouts")
        };
        let (host, path, none) = (HSTRING::from(host), HSTRING::from(path), PCWSTR::null());
        // SAFETY: strings and buffers outlive the calls that get them, with their sizes; the handles
        // close in the reverse order of their making.
        unsafe {
            let session = Handle::new(
                (api.WinHttpOpen)(w!("explorust"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY.0, none, none, 0),
                &api,
                "WinHttpOpen",
            )?;
            let connection = Handle::new((api.WinHttpConnect)(session.0, PCWSTR(host.as_ptr()), 443, 0), &api, "WinHttpConnect")?;
            let request = Handle::new(
                (api.WinHttpOpenRequest)(connection.0, w!("GET"), PCWSTR(path.as_ptr()), none, none, std::ptr::null(), WINHTTP_FLAG_SECURE.0),
                &api,
                "WinHttpOpenRequest",
            )?;
            bound(&request)?;
            ok((api.WinHttpSendRequest)(request.0, none, 0, std::ptr::null(), 0, 0, 0), "WinHttpSendRequest")?;
            bound(&request)?;
            ok((api.WinHttpReceiveResponse)(request.0, std::ptr::null_mut()), "WinHttpReceiveResponse")?;
            let mut status = 0u32;
            let mut size = size_of::<u32>() as u32;
            let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
            ok(
                (api.WinHttpQueryHeaders)(request.0, what, none, (&raw mut status).cast(), &mut size, std::ptr::null_mut()),
                "WinHttpQueryHeaders",
            )?;
            if status != 200 {
                return Err(Error::Status(status as u16));
            }
            let mut length = 0u64;
            let mut size = size_of::<u64>() as u32;
            let what = WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER64;
            let announced = (api.WinHttpQueryHeaders)(request.0, what, none, (&raw mut length).cast(), &mut size, std::ptr::null_mut())
                .as_bool()
                .then_some(length);
            let mut buffer = vec![0u8; 64 * 1024];
            let mut received = 0u64;
            loop {
                // Waits for the next bytes only: reading straight away would wait for a full buffer.
                bound(&request)?;
                let mut ready = 0;
                ok((api.WinHttpQueryDataAvailable)(request.0, &mut ready), "WinHttpQueryDataAvailable")?;
                let mut read = 0;
                if ready > 0 {
                    let most = ready.min(buffer.len() as u32);
                    ok((api.WinHttpReadData)(request.0, buffer.as_mut_ptr().cast(), most, &mut read), "WinHttpReadData")?;
                }
                if read == 0 {
                    return match announced {
                        Some(announced) if announced != received => Err(Error::Truncated { received, announced }),
                        _ => Ok(()),
                    };
                }
                received += u64::from(read);
                body(&buffer[..read as usize]).map_err(Error::Body)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_wait_outlives_the_limit_and_none_is_endless() {
        assert_eq!(timeouts(Duration::from_secs(25)), [5_000, 5_000, 25_000, 25_000]);
        assert_eq!(timeouts(Duration::from_millis(900)), [900; 4]);
        assert_eq!(timeouts(Duration::from_micros(3)), [1; 4]);
        assert_eq!(timeouts(Duration::MAX)[3], i32::MAX);
    }

    #[test]
    fn a_download_that_never_answers_is_left_behind_at_the_limit() {
        let began = Instant::now();
        let stuck = within(Duration::from_millis(50), |_, _| { std::thread::sleep(Duration::from_secs(20)); Ok(()) }, |_| Ok(()));
        assert_eq!(stuck, Err(Error::Timeout));
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn the_body_comes_whole_and_the_end_is_the_one_of_the_download() {
        let limit = Duration::from_secs(20);
        let two = |end: Result<(), Error>| move |_: Instant, piece: &mut dyn FnMut(&[u8]) -> Result<(), String>| {
            piece(b"ab").and_then(|()| piece(b"c")).map_err(Error::Body)?;
            end
        };
        let mut got = Vec::new();
        assert_eq!(within(limit, two(Ok(())), |b| { got.extend_from_slice(b); Ok(()) }), Ok(()));
        assert_eq!(got, b"abc");
        assert_eq!(within(limit, two(Err(Error::Status(404))), |_| Ok(())), Err(Error::Status(404)));
        assert_eq!(within(limit, two(Ok(())), |_| Err("full".into())), Err(Error::Body("full".into())));
    }

    /// `cargo test -p fetch -- --ignored`, on a machine with a network.
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "needs the network"]
    fn answers_and_refusals_of_a_real_server() {
        let limit = Duration::from_secs(20);
        let mut bytes = 0;
        get("www.microsoft.com", "/robots.txt", limit, |b| { bytes += b.len(); Ok(()) }).unwrap();
        assert!(bytes > 0);
        assert_eq!(get("msdl.microsoft.com", "/download/symbols/none.pdb/0/none.pdb", limit, |_| Ok(())), Err(Error::Status(404)));
        assert_eq!(get("www.microsoft.com", "/robots.txt", Duration::ZERO, |_| Ok(())), Err(Error::Timeout));
    }
}
