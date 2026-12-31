#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use std::ptr::{null, null_mut, NonNull};
#[cfg(windows)]
use std::time::{Duration, Instant};

#[cfg(windows)]
use windows_sys::w;
#[cfg(windows)]
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, HTTP_STATUS_OK, INTERNET_DEFAULT_HTTPS_PORT,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_COOKIES, WINHTTP_DISABLE_REDIRECTS,
    WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};
#[cfg(windows)]
use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

#[cfg(windows)]
pub(super) fn newer_version() -> Option<String> {
    let body = fetch_latest_release()?;
    newer_release(&body, env!("CARGO_PKG_VERSION"))
}

#[cfg(windows)]
pub(super) fn open_release() {
    // The OS opens this fixed HTTPS URL in the user's default browser.
    unsafe {
        ShellExecuteW(
            null_mut(),
            w!("open"),
            w!("https://github.com/SmugGnat/poe2-auto-flask/releases/latest"),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}

fn newer_release(body: &[u8], installed: &str) -> Option<String> {
    let release: serde_json::Value = serde_json::from_slice(body).ok()?;
    if release["draft"].as_bool()? || release["prerelease"].as_bool()? {
        return None;
    }
    let tag = release["tag_name"].as_str()?.strip_prefix('v')?;
    (version(tag)? > version(installed)?).then(|| tag.to_owned())
}

fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.');
    let mut version = [0; 3];
    for number in &mut version {
        let part = parts.next()?;
        if !part.bytes().all(|byte| byte.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(version)
}

#[cfg(windows)]
struct HttpHandle(NonNull<c_void>);

#[cfg(windows)]
impl Drop for HttpHandle {
    fn drop(&mut self) {
        // The handle belongs to this wrapper and outlives its child handles.
        unsafe { WinHttpCloseHandle(self.0.as_ptr()) };
    }
}

#[cfg(windows)]
fn fetch_latest_release() -> Option<Vec<u8>> {
    const TIMEOUT_MS: i32 = 3_000;
    const READ_DEADLINE: Duration = Duration::from_secs(10);
    const MAX_RESPONSE_BYTES: usize = 256 * 1024;

    let started = Instant::now();
    // The WinHTTP handles stay on this thread. Synchronous calls complete before
    // the pointers to local storage passed to them leave scope.
    unsafe {
        let session = HttpHandle(NonNull::new(WinHttpOpen(
            w!("PoE Auto Flask"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?);
        if WinHttpSetTimeouts(
            session.0.as_ptr(),
            TIMEOUT_MS,
            TIMEOUT_MS,
            TIMEOUT_MS,
            TIMEOUT_MS,
        ) == 0
        {
            return None;
        }
        let connection = HttpHandle(NonNull::new(WinHttpConnect(
            session.0.as_ptr(),
            w!("api.github.com"),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?);
        let request = HttpHandle(NonNull::new(WinHttpOpenRequest(
            connection.0.as_ptr(),
            w!("GET"),
            w!("/repos/SmugGnat/poe2-auto-flask/releases/latest"),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?);
        let disabled = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
        if WinHttpSetOption(
            request.0.as_ptr(),
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&raw const disabled).cast(),
            size_of::<u32>() as u32,
        ) == 0
            || WinHttpSendRequest(
                request.0.as_ptr(),
                w!("Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2026-03-10\r\n"),
                u32::MAX,
                null(),
                0,
                0,
                0,
            ) == 0
            || WinHttpReceiveResponse(request.0.as_ptr(), null_mut()) == 0
        {
            return None;
        }
        let mut status = 0u32;
        let mut status_size = size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0.as_ptr(),
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut status_size,
            null_mut(),
        ) == 0
            || status != HTTP_STATUS_OK
        {
            return None;
        }

        let mut body = Vec::new();
        let mut buffer = [0u8; 8192];
        while started.elapsed() < READ_DEADLINE {
            let mut read = 0;
            if WinHttpReadData(
                request.0.as_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut read,
            ) == 0
            {
                return None;
            }
            if read == 0 {
                return Some(body);
            }
            if body.len() + read as usize > MAX_RESPONSE_BYTES {
                return None;
            }
            body.extend_from_slice(&buffer[..read as usize]);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_numeric_release_versions() {
        let body = br#"{"tag_name":"v1.10.0","draft":false,"prerelease":false}"#;
        assert_eq!(newer_release(body, "1.9.9").as_deref(), Some("1.10.0"));
        assert_eq!(newer_release(body, "1.10.0"), None);
        assert_eq!(newer_release(body, "2.0.0"), None);
    }

    #[test]
    fn rejects_unstable_or_malformed_latest_release_data() {
        for body in [
            r#"{"tag_name":"v2.0.0","draft":true,"prerelease":false}"#,
            r#"{"tag_name":"v2.0.0","draft":false,"prerelease":true}"#,
            r#"{"tag_name":"v2.0.0-rc1","draft":false,"prerelease":false}"#,
            r#"{"tag_name":"v2.0.0.1","draft":false,"prerelease":false}"#,
            r#"{"tag_name":"v4294967296.0.0","draft":false,"prerelease":false}"#,
            r#"{"tag_name":"v2.0.0","draft":false}"#,
            r#"{"tag_name":"v2.0.0","draft":false,"prerelease":false"#,
        ] {
            assert_eq!(newer_release(body.as_bytes(), "1.0.0"), None, "{body}");
        }
    }
}
