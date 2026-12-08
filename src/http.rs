//! Small blocking HTTP(S) client on WinHTTP, so there is no extra TLS stack.

use windows::Win32::Networking::WinHttp::{
    SECURITY_FLAG_IGNORE_CERT_CN_INVALID, SECURITY_FLAG_IGNORE_CERT_DATE_INVALID,
    SECURITY_FLAG_IGNORE_CERT_WRONG_USAGE, SECURITY_FLAG_IGNORE_UNKNOWN_CA,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_SECURITY_FLAGS, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
};
use windows::core::{HSTRING, PCWSTR, w};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tls {
    Off,
    On,
    /// Riot's local APIs use self-signed certificates; only ever used for 127.0.0.1.
    SelfSigned,
}

pub struct Request<'a> {
    pub host: &'a str,
    pub port: u16,
    pub tls: Tls,
    pub verb: &'a str,
    pub path: &'a str,
    /// Extra header lines, each ending in `\r\n`.
    pub headers: &'a str,
    pub body: &'a [u8],
    /// Per send/receive step, not for the whole transfer.
    pub timeout_ms: u32,
}

struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: handle came from WinHttpOpen/Connect/OpenRequest and is closed once.
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// Status code and body, or `None` if the server could not be reached.
/// Redirects are followed.
pub fn send(req: &Request) -> Option<(u32, Vec<u8>)> {
    let loopback = req.host == "127.0.0.1";
    // SAFETY: every handle is wrapped in `Handle`; buffers outlive the calls using them.
    unsafe {
        let session = Handle(WinHttpOpen(
            w!("RiotAccountManager"),
            if loopback {
                WINHTTP_ACCESS_TYPE_NO_PROXY
            } else {
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
            },
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return None;
        }
        let t = req.timeout_ms as i32;
        let _ = WinHttpSetTimeouts(session.0, t, t, t * 2, t * 4);
        let connect = Handle(WinHttpConnect(
            session.0,
            &HSTRING::from(req.host),
            req.port,
            0,
        ));
        if connect.0.is_null() {
            return None;
        }
        let request = Handle(WinHttpOpenRequest(
            connect.0,
            &HSTRING::from(req.verb),
            &HSTRING::from(req.path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            if req.tls == Tls::Off {
                WINHTTP_OPEN_REQUEST_FLAGS(0)
            } else {
                WINHTTP_FLAG_SECURE
            },
        ));
        if request.0.is_null() {
            return None;
        }
        if req.tls == Tls::SelfSigned && loopback {
            let flags = SECURITY_FLAG_IGNORE_UNKNOWN_CA
                | SECURITY_FLAG_IGNORE_CERT_CN_INVALID
                | SECURITY_FLAG_IGNORE_CERT_DATE_INVALID
                | SECURITY_FLAG_IGNORE_CERT_WRONG_USAGE;
            WinHttpSetOption(
                Some(request.0),
                WINHTTP_OPTION_SECURITY_FLAGS,
                Some(&flags.to_ne_bytes()),
            )
            .ok()?;
        }

        let headers: Vec<u16> = req.headers.encode_utf16().collect();
        let body_ptr = (!req.body.is_empty()).then(|| req.body.as_ptr().cast());
        WinHttpSendRequest(
            request.0,
            (!headers.is_empty()).then_some(headers.as_slice()),
            body_ptr,
            req.body.len() as u32,
            req.body.len() as u32,
            0,
        )
        .ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;

        let mut status = 0u32;
        let mut len = size_of::<u32>() as u32;
        let mut index = 0u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut len,
            &mut index,
        )
        .ok()?;
        let mut response = Vec::new();
        loop {
            let mut available = 0u32;
            WinHttpQueryDataAvailable(request.0, &mut available).ok()?;
            if available == 0 {
                break;
            }
            let start = response.len();
            response.resize(start + available as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                response[start..].as_mut_ptr().cast(),
                available,
                &mut read,
            )
            .ok()?;
            response.truncate(start + read as usize);
        }
        Some((status, response))
    }
}
