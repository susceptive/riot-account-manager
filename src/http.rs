//! Small blocking HTTP(S) and WebSocket client on WinHTTP, so there is no
//! extra TLS stack.

use windows::Win32::Networking::WinHttp::{
    SECURITY_FLAG_IGNORE_CERT_CN_INVALID, SECURITY_FLAG_IGNORE_CERT_DATE_INVALID,
    SECURITY_FLAG_IGNORE_CERT_WRONG_USAGE, SECURITY_FLAG_IGNORE_UNKNOWN_CA,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_SECURITY_FLAGS,
    WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WINHTTP_WEB_SOCKET_BINARY_FRAGMENT_BUFFER_TYPE, WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE,
    WINHTTP_WEB_SOCKET_BUFFER_TYPE, WINHTTP_WEB_SOCKET_UTF8_FRAGMENT_BUFFER_TYPE,
    WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
    WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    WinHttpWebSocketCompleteUpgrade, WinHttpWebSocketReceive, WinHttpWebSocketSend,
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

/// A request handle with the connection and session it lives in; fields drop
/// in order, the request first.
struct Opened {
    request: Handle,
    _connect: Handle,
    _session: Handle,
}

/// Status code and body, or `None` if the server could not be reached.
/// Redirects are followed.
pub fn send(req: &Request) -> Option<(u32, Vec<u8>)> {
    send_with_progress(req, |_| {})
}

/// [`send`], calling `received` with the body length so far as it grows.
pub fn send_with_progress(
    req: &Request,
    mut received: impl FnMut(usize),
) -> Option<(u32, Vec<u8>)> {
    let opened = open(req)?;
    let status = exchange(&opened, req)?;
    // SAFETY: the handle lives in `opened`; `response` outlives each read into it.
    unsafe {
        let request = &opened.request;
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
            received(response.len());
        }
        Some((status, response))
    }
}

/// Session, connection and request for `req`, not sent yet.
fn open(req: &Request) -> Option<Opened> {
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
        Some(Opened {
            request,
            _connect: connect,
            _session: session,
        })
    }
}

/// Sends `req` on `opened` and waits for the status code.
fn exchange(opened: &Opened, req: &Request) -> Option<u32> {
    let request = &opened.request;
    // SAFETY: the handle lives in `opened`; header and body buffers outlive the calls.
    unsafe {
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
        Some(status)
    }
}

/// A WebSocket that sends and receives text messages, blocking.
pub struct WebSocket {
    socket: Handle,
    _http: Opened,
}

// SAFETY: WinHTTP handles may be used from any thread; a `WebSocket` is only
// ever used by one at a time (`&self` methods are not called concurrently).
unsafe impl Send for WebSocket {}

const ERROR_WINHTTP_TIMEOUT: u32 = 12002;

impl WebSocket {
    /// Upgrades a `GET` on `req.path`; `None` unless the server switched protocols.
    pub fn connect(req: &Request) -> Option<Self> {
        let http = open(req)?;
        // SAFETY: the request handle lives in `http`.
        unsafe {
            WinHttpSetOption(
                Some(http.request.0),
                WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET,
                None,
            )
            .ok()?;
        }
        if exchange(&http, req)? != 101 {
            return None;
        }
        // SAFETY: as above; the upgraded request yields the socket handle.
        let socket = Handle(unsafe { WinHttpWebSocketCompleteUpgrade(http.request.0, None) });
        (!socket.0.is_null()).then_some(Self {
            socket,
            _http: http,
        })
    }

    pub fn send(&self, text: &str) -> bool {
        // SAFETY: the socket handle is open; `text` outlives the call.
        let err = unsafe {
            WinHttpWebSocketSend(
                self.socket.0,
                WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE,
                Some(text.as_bytes()),
            )
        };
        err == 0
    }

    /// The next text message, waiting as long as it takes; `None` once the
    /// socket closes or fails. Binary messages are skipped.
    pub fn receive(&self) -> Option<String> {
        const CHUNK: usize = 4096;
        let mut message = Vec::new();
        loop {
            let start = message.len();
            message.resize(start + CHUNK, 0);
            let mut read = 0u32;
            let mut kind = WINHTTP_WEB_SOCKET_BUFFER_TYPE(0);
            // SAFETY: the socket handle is open; the buffer has `CHUNK` bytes from `start`.
            let err = unsafe {
                WinHttpWebSocketReceive(
                    self.socket.0,
                    message[start..].as_mut_ptr().cast(),
                    CHUNK as u32,
                    &mut read,
                    &mut kind,
                )
            };
            message.truncate(start + read as usize);
            match (err, kind) {
                // A quiet socket outlasting the receive timeout is still open.
                (ERROR_WINHTTP_TIMEOUT, _) => {}
                (0, WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE) => {
                    return String::from_utf8(message).ok();
                }
                (0, WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE) => message.clear(),
                // Fragments of a longer message: keep reading.
                (
                    0,
                    WINHTTP_WEB_SOCKET_UTF8_FRAGMENT_BUFFER_TYPE
                    | WINHTTP_WEB_SOCKET_BINARY_FRAGMENT_BUFFER_TYPE,
                ) => {}
                // Closed by the server, or broken.
                _ => return None,
            }
        }
    }
}
