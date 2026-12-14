//! Private WinHTTP session for the public release feed. No browser state is shared.
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use url::{Position, Url};
use windows_sys::{
    Win32::{Foundation::GetLastError, Networking::WinHttp::*},
    core::w,
};

const LATEST: &str =
    "https://github.com/sub-north/sub-search-releases/releases/latest/download/update.json";
const TAG: &str = "https://github.com/sub-north/sub-search-releases/releases/download/build-";

fn build_asset(url: &str) -> Option<&str> {
    let (number, name) = url.strip_prefix(TAG)?.split_once('/')?;
    (!number.is_empty() && number.bytes().all(|c| c.is_ascii_digit())).then_some(name)
}

fn initial(url: &str) -> Result<Url, ()> {
    if url != LATEST
        && !matches!(
            build_asset(url),
            Some("Sub-Search.exe" | "WebView2Loader.dll")
        )
    {
        return Err(());
    }
    Url::parse(url).map_err(|_| ())
}

fn redirect(from: &Url, location: &str) -> Result<Url, ()> {
    let next = from.join(location).map_err(|_| ())?;
    if next.scheme() != "https"
        || !next.username().is_empty()
        || next.password().is_some()
        || next.port().is_some()
        || next.fragment().is_some()
    {
        return Err(());
    }
    match next.host_str() {
        Some("github.com")
            if from.as_str() == LATEST && build_asset(next.as_str()) == Some("update.json") =>
        {
            Ok(next)
        }
        Some(
            "release-assets.githubusercontent.com"
            | "objects.githubusercontent.com"
            | "github-releases.githubusercontent.com",
        ) => Ok(next),
        _ => Err(()),
    }
}

pub(super) fn get(url: &str, max: usize) -> Result<Vec<u8>, ()> {
    let url = initial(url)?;
    let deadline =
        Instant::now() + Duration::from_secs(if url.as_str() == LATEST { 12 } else { 90 });
    // WinHTTP timeouts apply per operation. Bound the caller's wait even during
    // a slow proxy lookup or a pending synchronous read.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .spawn(move || {
            let _ = tx.send(fetch(url, max, deadline));
        })
        .map_err(|_| ())?;
    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| ())?
}

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
impl Handle {
    fn new(handle: *mut c_void) -> Result<Self, ()> {
        if handle.is_null() {
            Err(())
        } else {
            Ok(Self(handle))
        }
    }
    fn option(&self, key: u32, value: u32) -> Result<(), u32> {
        let ok = unsafe {
            WinHttpSetOption(
                self.0,
                key,
                (&raw const value).cast(),
                size_of::<u32>() as u32,
            )
        };
        (ok != 0)
            .then_some(())
            .ok_or_else(|| unsafe { GetLastError() })
    }
    fn header(&self, key: u32) -> Result<Option<String>, ()> {
        let mut text = [0u16; 8192];
        let mut bytes = size_of_val(&text) as u32;
        let ok = unsafe {
            WinHttpQueryHeaders(
                self.0,
                key,
                null(),
                text.as_mut_ptr().cast(),
                &mut bytes,
                null_mut(),
            )
        };
        if ok == 0 {
            if unsafe { GetLastError() } == ERROR_WINHTTP_HEADER_NOT_FOUND {
                return Ok(None);
            }
            return Err(());
        }
        // The returned byte count excludes the UTF-16 terminator.
        String::from_utf16(&text[..bytes as usize / 2])
            .map(Some)
            .map_err(|_| ())
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn fetch(mut url: Url, max: usize, deadline: Instant) -> Result<Vec<u8>, ()> {
    let session = Handle::new(unsafe {
        WinHttpOpen(
            w!("SubSearch"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        )
    })?;
    // Limit address attempts where WinHTTP supports it. Never retry a failed GET.
    match session.option(WINHTTP_OPTION_CONNECT_RETRIES, 1) {
        Ok(()) | Err(ERROR_WINHTTP_INVALID_OPTION) => {}
        Err(_) => return Err(()),
    }
    if unsafe { WinHttpSetTimeouts(session.0, 4000, 4000, 4000, 4000) } == 0 {
        return Err(());
    }
    // At most two redirects, latest to tagged release to the asset CDN.
    for hop in 0..=2 {
        if Instant::now() >= deadline {
            return Err(());
        }
        let host = wide(url.host_str().ok_or(())?);
        let path = wide(&url[Position::BeforePath..]);
        let connection = Handle::new(unsafe {
            WinHttpConnect(session.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0)
        })?;
        let request = Handle::new(unsafe {
            WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                path.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_ESCAPE_DISABLE_QUERY,
            )
        })?;
        request
            .option(
                WINHTTP_OPTION_DISABLE_FEATURE,
                WINHTTP_DISABLE_REDIRECTS
                    | WINHTTP_DISABLE_COOKIES
                    | WINHTTP_DISABLE_AUTHENTICATION,
            )
            .map_err(|_| ())?;
        if unsafe { WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) } == 0
            || Instant::now() >= deadline
            || unsafe { WinHttpReceiveResponse(request.0, null_mut()) } == 0
        {
            return Err(());
        }
        match request.header(WINHTTP_QUERY_STATUS_CODE)?.as_deref() {
            Some("200") => {
                let len = request
                    .header(WINHTTP_QUERY_CONTENT_LENGTH)?
                    .map(|s| s.parse::<usize>())
                    .transpose()
                    .map_err(|_| ())?;
                return body(max, len, deadline, |buf| {
                    let mut count = 0;
                    let ok = unsafe {
                        WinHttpReadData(
                            request.0,
                            buf.as_mut_ptr().cast(),
                            buf.len() as u32,
                            &mut count,
                        )
                    };
                    (ok != 0).then_some(count as usize).ok_or(())
                });
            }
            Some("301" | "302" | "303" | "307" | "308") if hop < 2 => {
                url = redirect(&url, &request.header(WINHTTP_QUERY_LOCATION)?.ok_or(())?)?;
            }
            _ => return Err(()),
        }
    }
    Err(())
}

fn body(
    max: usize,
    length: Option<usize>,
    deadline: Instant,
    mut read: impl FnMut(&mut [u8]) -> Result<usize, ()>,
) -> Result<Vec<u8>, ()> {
    let limit = length.unwrap_or(max);
    if limit == 0 || limit > max {
        return Err(());
    }
    let mut data = Vec::new();
    let mut buf = [0u8; 32 * 1024];
    while Instant::now() < deadline {
        // Probe one byte past the limit even without a Content-Length header.
        let remaining = limit - data.len();
        let size = buf.len().min(remaining.saturating_add(1));
        let n = read(&mut buf[..size])?;
        if n > remaining || n > size || Instant::now() >= deadline {
            return Err(());
        }
        if n == 0 {
            return (!data.is_empty() && length.is_none_or(|len| data.len() == len))
                .then_some(data)
                .ok_or(());
        }
        data.try_reserve(n).map_err(|_| ())?;
        data.extend_from_slice(&buf[..n]);
    }
    Err(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str =
        "https://github.com/sub-north/sub-search-releases/releases/latest/download/update.json";
    const BUILD: &str =
        "https://github.com/sub-north/sub-search-releases/releases/download/build-91/";

    #[test]
    fn only_fixed_release_assets_can_start_requests() {
        assert!(initial(MANIFEST).is_ok());
        for asset in ["Sub-Search.exe", "WebView2Loader.dll"] {
            assert!(initial(&format!("{BUILD}{asset}")).is_ok());
        }
        for invalid in [
            MANIFEST.replace("https:", "http:"),
            MANIFEST.replace("github.com", "example.com"),
            MANIFEST.replace("sub-north", "other"),
            format!("{MANIFEST}?data=1"),
            format!("{BUILD}update.json"),
            format!("{BUILD}other.exe"),
            format!("{BUILD}Sub-Search.exe").replace("build-91", "build-beta"),
        ] {
            assert!(initial(&invalid).is_err());
        }
    }

    #[test]
    fn github_can_resolve_latest_then_send_to_release_cdn() {
        let latest = initial(MANIFEST).unwrap();
        let tagged = redirect(&latest, &format!("{BUILD}update.json")).unwrap();
        let cdn = "https://release-assets.githubusercontent.com/github-production-release-asset/123/abc?sig=ab%2Fc%3D&v=1";
        assert_eq!(redirect(&tagged, cdn).unwrap().as_str(), cdn);
        for invalid in [
            "http://release-assets.githubusercontent.com/path",
            "https://release-assets.githubusercontent.com.example.com/path",
            "https://user@release-assets.githubusercontent.com/path",
            "https://objects.githubusercontent.com:8443/path",
            "/sub-north/sub-search-releases/releases/download/build-2/Sub-Search.exe",
            "/another/project/releases/download/build-1/update.json",
        ] {
            assert!(redirect(&latest, invalid).is_err());
        }
    }

    #[test]
    fn bounded_read_checks_actual_bytes_and_declared_length() {
        use std::io::Read;
        let read = |mut data: &[u8], len| {
            body(4, len, Instant::now() + Duration::from_secs(1), |buf| {
                data.read(buf).map_err(|_| ())
            })
        };
        assert_eq!(read(b"abcd", None).unwrap(), b"abcd");
        assert_eq!(read(b"abc", Some(3)).unwrap(), b"abc");
        assert!(read(b"abcde", None).is_err());
        assert!(read(b"abc", Some(4)).is_err());
        assert!(read(b"abc", Some(2)).is_err());
        assert!(read(b"", None).is_err());
        let later = Instant::now() + Duration::from_secs(1);
        assert!(body(4, Some(5), later, |_| panic!()).is_err());
        assert!(body(4, None, Instant::now(), |_| panic!()).is_err());
        assert!(body(4, None, later, |_| Err(())).is_err());
    }
}
