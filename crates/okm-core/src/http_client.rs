use crate::CoreError;
use std::path::Path;
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub is_https: bool,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub proxy_url: Option<String>,
    pub timeout_secs: u32,
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
    pub retry_after_secs: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct HttpBytesResponse {
    pub status: u16,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct HttpDownloadResult {
    pub status: u16,
    pub total_bytes: u64,
    pub sha256: String,
}

pub fn parse_http_url(raw_url: &str) -> Result<ParsedUrl, CoreError> {
    let trimmed = raw_url.trim();
    let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(CoreError::InvalidConfig(format!(
            "URL must start with http:// or https://: {trimmed}"
        )));
    };

    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => match rest.find('?') {
            Some(qidx) => (&rest[..qidx], &rest[qidx..]),
            None => (rest, "/"),
        },
    };

    if authority.is_empty() {
        return Err(CoreError::InvalidConfig(format!(
            "missing host in URL: {trimmed}"
        )));
    }

    let default_port = if is_https { 443 } else { 80 };
    let (host, port) = if authority.starts_with('[') {
        if let Some(close) = authority.find(']') {
            let h = &authority[1..close];
            let tail = &authority[close + 1..];
            let p = if let Some(port_str) = tail.strip_prefix(':') {
                port_str.parse::<u16>().map_err(|_| {
                    CoreError::InvalidConfig(format!("invalid port in URL: {trimmed}"))
                })?
            } else if tail.is_empty() {
                default_port
            } else {
                return Err(CoreError::InvalidConfig(format!(
                    "invalid IPv6 authority in URL: {trimmed}"
                )));
            };
            (h.to_string(), p)
        } else {
            return Err(CoreError::InvalidConfig(format!(
                "unclosed IPv6 host in URL: {trimmed}"
            )));
        }
    } else if let Some(colon) = authority.rfind(':') {
        let h = &authority[..colon];
        let port_str = &authority[colon + 1..];
        let p = port_str
            .parse::<u16>()
            .map_err(|_| CoreError::InvalidConfig(format!("invalid port in URL: {trimmed}")))?;
        (h.to_string(), p)
    } else {
        (authority.to_string(), default_port)
    };

    if host.is_empty() {
        return Err(CoreError::InvalidConfig(format!(
            "empty host in URL: {trimmed}"
        )));
    }

    let path_norm = if path_and_query.starts_with('?') {
        format!("/{path_and_query}")
    } else {
        path_and_query.to_string()
    };

    Ok(ParsedUrl {
        is_https,
        host,
        port,
        path_and_query: path_norm,
    })
}

pub fn send_http_request(req: &HttpRequest) -> Result<HttpResponse, CoreError> {
    #[cfg(windows)]
    {
        winhttp_impl::send_winhttp(req)
    }
    #[cfg(not(windows))]
    {
        let _ = req;
        Err(CoreError::InvalidConfig(
            "HTTP client is only supported on Windows".into(),
        ))
    }
}

pub fn send_http_request_bytes(
    req: &HttpRequest,
    max_bytes: usize,
) -> Result<HttpBytesResponse, CoreError> {
    #[cfg(windows)]
    {
        winhttp_impl::send_winhttp_bytes(req, max_bytes)
    }
    #[cfg(not(windows))]
    {
        let _ = (req, max_bytes);
        Err(CoreError::InvalidConfig(
            "HTTP client is only supported on Windows".into(),
        ))
    }
}

pub fn download_http_to_file<F>(
    req: &HttpRequest,
    dest_path: &Path,
    cancel: &AtomicBool,
    max_bytes: u64,
    on_progress: F,
) -> Result<HttpDownloadResult, CoreError>
where
    F: FnMut(u64, Option<u64>),
{
    #[cfg(windows)]
    {
        winhttp_impl::download_winhttp(req, dest_path, cancel, max_bytes, on_progress)
    }
    #[cfg(not(windows))]
    {
        let _ = (req, dest_path, cancel, max_bytes, on_progress);
        Err(CoreError::InvalidConfig(
            "HTTP client is only supported on Windows".into(),
        ))
    }
}

#[cfg(windows)]
mod winhttp_impl {
    use super::{parse_http_url, HttpDownloadResult, HttpRequest, HttpResponse};
    use crate::CoreError;
    use sha2::{Digest, Sha256};
    use std::ffi::c_void;
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::Path;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    type HInternet = *mut c_void;

    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_ACCESS_TYPE_NAMED_PROXY: u32 = 3;
    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
    const WINHTTP_ADDREQ_FLAG_REPLACE: u32 = 0x8000_0000;
    const WINHTTP_QUERY_CONTENT_LENGTH: u32 = 5;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_RETRY_AFTER: u32 = 46;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            psz_agent_w: *const u16,
            dw_access_type: u32,
            psz_proxy_w: *const u16,
            psz_proxy_bypass_w: *const u16,
            dw_flags: u32,
        ) -> HInternet;

        fn WinHttpCloseHandle(h_internet: HInternet) -> i32;

        fn WinHttpSetTimeouts(
            h_internet: HInternet,
            n_resolve_timeout: i32,
            n_connect_timeout: i32,
            n_send_timeout: i32,
            n_receive_timeout: i32,
        ) -> i32;

        fn WinHttpConnect(
            h_session: HInternet,
            pswz_server_name: *const u16,
            n_server_port: u16,
            dw_reserved: u32,
        ) -> HInternet;

        fn WinHttpOpenRequest(
            h_connect: HInternet,
            pwsz_verb: *const u16,
            pwsz_object_name: *const u16,
            pwsz_version: *const u16,
            pwsz_referrer: *const u16,
            ppwsz_accept_types: *const *const u16,
            dw_flags: u32,
        ) -> HInternet;

        fn WinHttpAddRequestHeaders(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            dw_modifiers: u32,
        ) -> i32;

        fn WinHttpSendRequest(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *mut c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> i32;

        fn WinHttpReceiveResponse(h_request: HInternet, lp_reserved: *mut c_void) -> i32;

        fn WinHttpQueryHeaders(
            h_request: HInternet,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> i32;

        fn WinHttpQueryDataAvailable(
            h_request: HInternet,
            lpdw_number_of_bytes_available: *mut u32,
        ) -> i32;

        fn WinHttpReadData(
            h_request: HInternet,
            lp_buffer: *mut c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> i32;
    }

    struct WinHttpHandle(HInternet);
    impl Drop for WinHttpHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn normalize_proxy(raw: &str) -> String {
        let mut s = raw.trim().to_string();
        if let Some(rest) = s.strip_prefix("http://") {
            s = rest.to_string();
        } else if let Some(rest) = s.strip_prefix("https://") {
            s = rest.to_string();
        }
        s.trim_end_matches('/').to_string()
    }

    fn open_and_send_request(
        req: &HttpRequest,
    ) -> Result<(WinHttpHandle, WinHttpHandle, WinHttpHandle, u16), CoreError> {
        let parsed = parse_http_url(&req.url)?;
        let ua_w = to_wide(concat!("GemikamiAtelier/", env!("CARGO_PKG_VERSION")));

        let proxy_clean = req
            .proxy_url
            .as_deref()
            .map(normalize_proxy)
            .filter(|s| !s.is_empty());

        let h_session = if let Some(ref proxy) = proxy_clean {
            let proxy_w = to_wide(proxy);
            let h = unsafe {
                WinHttpOpen(
                    ua_w.as_ptr(),
                    WINHTTP_ACCESS_TYPE_NAMED_PROXY,
                    proxy_w.as_ptr(),
                    ptr::null(),
                    0,
                )
            };
            if h.is_null() {
                return Err(CoreError::Io(std::io::Error::last_os_error()));
            }
            WinHttpHandle(h)
        } else {
            let mut h = unsafe {
                WinHttpOpen(
                    ua_w.as_ptr(),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    ptr::null(),
                    ptr::null(),
                    0,
                )
            };
            if h.is_null() {
                h = unsafe {
                    WinHttpOpen(
                        ua_w.as_ptr(),
                        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                        ptr::null(),
                        ptr::null(),
                        0,
                    )
                };
            }
            if h.is_null() {
                return Err(CoreError::Io(std::io::Error::last_os_error()));
            }
            WinHttpHandle(h)
        };

        let timeout_ms = (req.timeout_secs.clamp(5, 300) as i32) * 1000;
        let connect_ms = timeout_ms.min(20_000);
        unsafe {
            WinHttpSetTimeouts(h_session.0, connect_ms, connect_ms, timeout_ms, timeout_ms);
        }

        let host_w = to_wide(&parsed.host);
        let h_connect = WinHttpHandle(unsafe {
            WinHttpConnect(h_session.0, host_w.as_ptr(), parsed.port, 0)
        });
        if h_connect.0.is_null() {
            return Err(CoreError::Io(std::io::Error::last_os_error()));
        }

        let verb_w = to_wide(&req.method.to_ascii_uppercase());
        let path_w = to_wide(&parsed.path_and_query);
        let flags = if parsed.is_https { WINHTTP_FLAG_SECURE } else { 0 };
        let h_request = WinHttpHandle(unsafe {
            WinHttpOpenRequest(
                h_connect.0,
                verb_w.as_ptr(),
                path_w.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                flags,
            )
        });
        if h_request.0.is_null() {
            return Err(CoreError::Io(std::io::Error::last_os_error()));
        }

        let mut has_content_type = false;
        let mut header_lines = String::new();
        for (k, v) in &req.headers {
            let kt = k.trim();
            if kt.is_empty() {
                continue;
            }
            if kt.eq_ignore_ascii_case("content-type") {
                has_content_type = true;
            }
            header_lines.push_str(kt);
            header_lines.push_str(": ");
            header_lines.push_str(v.trim());
            header_lines.push_str("\r\n");
        }
        if req.body.is_some() && !has_content_type {
            header_lines.push_str("Content-Type: application/json; charset=utf-8\r\n");
        }
        if !header_lines.is_empty() {
            let hdr_w = to_wide(&header_lines);
            let ok = unsafe {
                WinHttpAddRequestHeaders(
                    h_request.0,
                    hdr_w.as_ptr(),
                    u32::MAX,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                )
            };
            if ok == 0 {
                return Err(CoreError::Io(std::io::Error::last_os_error()));
            }
        }

        let (body_ptr, body_len) = match &req.body {
            Some(bytes) if !bytes.is_empty() => {
                (bytes.as_ptr() as *mut c_void, bytes.len() as u32)
            }
            _ => (ptr::null_mut(), 0),
        };

        let ok_send = unsafe {
            WinHttpSendRequest(
                h_request.0,
                ptr::null(),
                0,
                body_ptr,
                body_len,
                body_len,
                0,
            )
        };
        if ok_send == 0 {
            return Err(CoreError::Io(std::io::Error::last_os_error()));
        }

        let ok_recv = unsafe { WinHttpReceiveResponse(h_request.0, ptr::null_mut()) };
        if ok_recv == 0 {
            return Err(CoreError::Io(std::io::Error::last_os_error()));
        }

        let mut status_code: u32 = 0;
        let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
        let ok_status = unsafe {
            WinHttpQueryHeaders(
                h_request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                ptr::null(),
                &mut status_code as *mut u32 as *mut c_void,
                &mut status_size,
                ptr::null_mut(),
            )
        };
        if ok_status == 0 {
            return Err(CoreError::Io(std::io::Error::last_os_error()));
        }

        Ok((h_session, h_connect, h_request, status_code as u16))
    }

    pub(super) fn send_winhttp_bytes(
        req: &HttpRequest,
        max_bytes: usize,
    ) -> Result<super::HttpBytesResponse, CoreError> {
        let (_h_session, _h_connect, h_request, status_code) = open_and_send_request(req)?;
        let cap = max_bytes.max(1);
        let mut out_bytes = Vec::new();
        loop {
            let mut avail: u32 = 0;
            let ok_avail = unsafe { WinHttpQueryDataAvailable(h_request.0, &mut avail) };
            if ok_avail == 0 {
                return Err(CoreError::Io(std::io::Error::last_os_error()));
            }
            if avail == 0 {
                break;
            }
            let chunk_size = (avail as usize).min(65_536);
            if out_bytes.len().saturating_add(chunk_size) > cap {
                return Err(CoreError::InvalidConfig(format!(
                    "HTTP response exceeded {cap} byte limit"
                )));
            }
            let mut buf = vec![0u8; chunk_size];
            let mut read: u32 = 0;
            let ok_read = unsafe {
                WinHttpReadData(
                    h_request.0,
                    buf.as_mut_ptr() as *mut c_void,
                    chunk_size as u32,
                    &mut read,
                )
            };
            if ok_read == 0 {
                return Err(CoreError::Io(std::io::Error::last_os_error()));
            }
            if read == 0 {
                break;
            }
            out_bytes.extend_from_slice(&buf[..read as usize]);
        }
        Ok(super::HttpBytesResponse {
            status: status_code,
            bytes: out_bytes,
        })
    }

    pub(super) fn send_winhttp(req: &HttpRequest) -> Result<HttpResponse, CoreError> {
        let (_h_session, _h_connect, h_request, status_code) = open_and_send_request(req)?;

        let retry_after_secs = if status_code == 429 || status_code == 503 {
            let mut ra_buf = [0u16; 64];
            let mut ra_bytes = (ra_buf.len() * std::mem::size_of::<u16>()) as u32;
            let ok_ra = unsafe {
                WinHttpQueryHeaders(
                    h_request.0,
                    WINHTTP_QUERY_RETRY_AFTER,
                    ptr::null(),
                    ra_buf.as_mut_ptr() as *mut c_void,
                    &mut ra_bytes,
                    ptr::null_mut(),
                )
            };
            if ok_ra != 0 && ra_bytes > 0 {
                let len = (ra_bytes as usize / std::mem::size_of::<u16>()).min(ra_buf.len());
                let raw = String::from_utf16_lossy(&ra_buf[..len]);
                raw.trim().parse::<u64>().ok().map(|s| s.clamp(1, 60))
            } else {
                None
            }
        } else {
            None
        };

        let mut out_bytes = Vec::new();
        loop {
            let mut avail: u32 = 0;
            let ok_avail = unsafe { WinHttpQueryDataAvailable(h_request.0, &mut avail) };
            if ok_avail == 0 {
                return Err(CoreError::Io(std::io::Error::last_os_error()));
            }
            if avail == 0 {
                break;
            }
            let chunk_size = (avail as usize).min(65_536);
            if out_bytes.len() + chunk_size > MAX_RESPONSE_BYTES {
                return Err(CoreError::InvalidConfig(
                    "HTTP response exceeded 16 MB limit".into(),
                ));
            }
            let mut buf = vec![0u8; chunk_size];
            let mut read: u32 = 0;
            let ok_read = unsafe {
                WinHttpReadData(
                    h_request.0,
                    buf.as_mut_ptr() as *mut c_void,
                    chunk_size as u32,
                    &mut read,
                )
            };
            if ok_read == 0 {
                return Err(CoreError::Io(std::io::Error::last_os_error()));
            }
            if read == 0 {
                break;
            }
            out_bytes.extend_from_slice(&buf[..read as usize]);
        }

        Ok(HttpResponse {
            status: status_code,
            body: String::from_utf8_lossy(&out_bytes).into_owned(),
            retry_after_secs,
        })
    }

    pub(super) fn download_winhttp<F>(
        req: &HttpRequest,
        dest_path: &Path,
        cancel: &AtomicBool,
        max_bytes: u64,
        mut on_progress: F,
    ) -> Result<HttpDownloadResult, CoreError>
    where
        F: FnMut(u64, Option<u64>),
    {
        let (_h_session, _h_connect, h_request, status_code) = open_and_send_request(req)?;
        if status_code != 200 {
            return Ok(HttpDownloadResult {
                status: status_code,
                total_bytes: 0,
                sha256: String::new(),
            });
        }

        let mut cl_buf = [0u16; 64];
        let mut cl_bytes = (cl_buf.len() * std::mem::size_of::<u16>()) as u32;
        let content_length = unsafe {
            if WinHttpQueryHeaders(
                h_request.0,
                WINHTTP_QUERY_CONTENT_LENGTH,
                ptr::null(),
                cl_buf.as_mut_ptr() as *mut c_void,
                &mut cl_bytes,
                ptr::null_mut(),
            ) != 0
                && cl_bytes > 0
            {
                let len = (cl_bytes as usize / std::mem::size_of::<u16>()).min(cl_buf.len());
                String::from_utf16_lossy(&cl_buf[..len])
                    .trim()
                    .trim_matches('\0')
                    .parse::<u64>()
                    .ok()
            } else {
                None
            }
        };
        if let Some(cl) = content_length {
            if cl > max_bytes {
                return Err(CoreError::InvalidConfig(format!(
                    "download size {cl} exceeds maximum allowed limit of {max_bytes} bytes"
                )));
            }
        }

        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = File::create(dest_path)?;
        let mut hasher = Sha256::new();
        let mut total_bytes: u64 = 0;
        let mut last_reported_bytes: u64 = 0;
        let mut last_report_at = Instant::now();
        let mut buf = vec![0u8; 64 * 1024];

        let stream_res: Result<(), CoreError> = (|| {
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(CoreError::InvalidConfig("下载已取消".into()));
                }
                let mut avail: u32 = 0;
                if unsafe { WinHttpQueryDataAvailable(h_request.0, &mut avail) } == 0 {
                    return Err(CoreError::Io(std::io::Error::last_os_error()));
                }
                if avail == 0 {
                    break;
                }
                let want = (avail as usize).min(buf.len()) as u32;
                let mut read: u32 = 0;
                if unsafe {
                    WinHttpReadData(
                        h_request.0,
                        buf.as_mut_ptr() as *mut c_void,
                        want,
                        &mut read,
                    )
                } == 0
                {
                    return Err(CoreError::Io(std::io::Error::last_os_error()));
                }
                if read == 0 {
                    break;
                }
                let next_total = total_bytes.saturating_add(read as u64);
                if next_total > max_bytes {
                    return Err(CoreError::InvalidConfig(format!(
                        "download exceeded maximum allowed limit of {max_bytes} bytes"
                    )));
                }
                let chunk = &buf[..read as usize];
                file.write_all(chunk)?;
                hasher.update(chunk);
                total_bytes = next_total;

                if total_bytes.saturating_sub(last_reported_bytes) >= 128 * 1024
                    || last_report_at.elapsed() >= Duration::from_millis(100)
                {
                    last_reported_bytes = total_bytes;
                    last_report_at = Instant::now();
                    on_progress(total_bytes, content_length);
                }
            }
            file.flush()?;
            Ok(())
        })();

        drop(file);
        if let Err(e) = stream_res {
            let _ = fs::remove_file(dest_path);
            return Err(e);
        }

        on_progress(total_bytes, content_length);
        Ok(HttpDownloadResult {
            status: status_code,
            total_bytes,
            sha256: hex::encode(hasher.finalize()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn parse_urls_variants() {
        let u1 = parse_http_url("https://api.openai.com/v1/chat/completions").unwrap();
        assert!(u1.is_https);
        assert_eq!(u1.host, "api.openai.com");
        assert_eq!(u1.port, 443);
        assert_eq!(u1.path_and_query, "/v1/chat/completions");

        let u2 = parse_http_url("http://127.0.0.1:11434/v1/models?foo=bar").unwrap();
        assert!(!u2.is_https);
        assert_eq!(u2.host, "127.0.0.1");
        assert_eq!(u2.port, 11434);
        assert_eq!(u2.path_and_query, "/v1/models?foo=bar");

        let u3 = parse_http_url("http://[::1]:8080").unwrap();
        assert_eq!(u3.host, "::1");
        assert_eq!(u3.port, 8080);
        assert_eq!(u3.path_and_query, "/");

        assert!(parse_http_url("ftp://example.com").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn winhttp_loopback_post_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut acc = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                acc.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&acc);
                if text.contains("{\"hello\":\"world\"}") {
                    break;
                }
            }
            let req_text = String::from_utf8_lossy(&acc).into_owned();
            assert!(req_text.contains("POST /v1/echo"));
            assert!(req_text.contains("X-Test-Header: gemikami"));
            assert!(req_text.contains("{\"hello\":\"world\"}"));
            let resp_body = "{\"ok\":true}";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });

        let resp = send_http_request(&HttpRequest {
            method: "POST".into(),
            url: format!("http://127.0.0.1:{}/v1/echo", addr.port()),
            headers: vec![("X-Test-Header".into(), "gemikami".into())],
            body: Some(b"{\"hello\":\"world\"}".to_vec()),
            proxy_url: None,
            timeout_secs: 10,
        })
        .unwrap();

        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, "{\"ok\":true}");
        server.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn winhttp_loopback_download_streams_and_hashes() {
        use sha2::{Digest, Sha256};

        let payload: Vec<u8> = (0..(300 * 1024)).map(|i| (i * 37 % 251) as u8).collect();
        let expected_sha = hex::encode(Sha256::digest(&payload));
        let server_payload = payload.clone();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                server_payload.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&server_payload).unwrap();
        });

        let dest = std::env::temp_dir().join(format!(
            "okm_dl_test_{}.bin",
            uuid::Uuid::new_v4().simple()
        ));
        let cancel = AtomicBool::new(false);
        let mut ticks = Vec::new();

        let res = download_http_to_file(
            &HttpRequest {
                method: "GET".into(),
                url: format!("http://127.0.0.1:{}/pkg.zip", addr.port()),
                headers: Vec::new(),
                body: None,
                proxy_url: None,
                timeout_secs: 15,
            },
            &dest,
            &cancel,
            10 * 1024 * 1024,
            |got, total| ticks.push((got, total)),
        )
        .unwrap();

        assert_eq!(res.status, 200);
        assert_eq!(res.total_bytes, payload.len() as u64);
        assert_eq!(res.sha256, expected_sha);
        assert!(!ticks.is_empty());
        assert_eq!(ticks.last().unwrap().0, payload.len() as u64);
        assert_eq!(ticks.last().unwrap().1, Some(payload.len() as u64));
        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        let _ = std::fs::remove_file(&dest);
        server.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn winhttp_loopback_bytes_roundtrip_binary_payload() {
        let payload = vec![0xFFu8, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x89, 0xAB];
        let server_payload = payload.clone();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                server_payload.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&server_payload).unwrap();
        });

        let resp = send_http_request_bytes(
            &HttpRequest {
                method: "GET".into(),
                url: format!("http://127.0.0.1:{}/cover.jpg", addr.port()),
                headers: Vec::new(),
                body: None,
                proxy_url: None,
                timeout_secs: 10,
            },
            1024 * 1024,
        )
        .unwrap();

        assert_eq!(resp.status, 200);
        assert_eq!(resp.bytes, payload);
        server.join().unwrap();
    }
}
