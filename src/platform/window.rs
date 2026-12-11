//! Top-level window discovery and focus control.

use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowRect, GetWindowTextLengthW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_RESTORE, SetForegroundWindow,
    SetWindowDisplayAffinity, ShowWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};
use windows::core::BOOL;

use super::input;

pub fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: plain query on a window handle; invalid handles yield pid 0.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

struct Search<'a> {
    pids: &'a [u32],
    found: Vec<HWND>,
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut Search passed by `visible_windows` for the duration of EnumWindows.
    let search = unsafe { &mut *(lparam.0 as *mut Search) };
    // SAFETY: plain query on a handle EnumWindows just gave us.
    if unsafe { IsWindowVisible(hwnd) }.as_bool() && search.pids.contains(&pid_of(hwnd)) {
        search.found.push(hwnd);
    }
    true.into()
}

/// Visible top-level windows (minimized ones included) owned by any of `pids`.
fn visible_windows(pids: &[u32]) -> Vec<HWND> {
    let mut search = Search {
        pids,
        found: Vec::new(),
    };
    // SAFETY: `search` outlives the synchronous EnumWindows call.
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut search as *mut Search as isize));
    }
    search.found
}

/// False while hidden (e.g. in the tray); minimized windows count as visible.
pub fn is_visible(hwnd: HWND) -> bool {
    // SAFETY: plain query on a window handle; invalid handles yield false.
    unsafe { IsWindowVisible(hwnd) }.as_bool()
}

/// Whether any of `pids` shows a window. A game that crashed or hung on exit
/// can linger as a windowless process for hours.
pub fn has_window(pids: &[u32]) -> bool {
    !visible_windows(pids).is_empty()
}

/// Largest titled window of `pids`, at least 200x200.
pub fn main_window_of(pids: &[u32]) -> Option<HWND> {
    visible_windows(pids)
        .into_iter()
        // SAFETY: plain queries on live window handles.
        .filter(|&h| unsafe { GetWindowTextLengthW(h) } > 0)
        .filter_map(|h| {
            let mut r = RECT::default();
            unsafe { GetWindowRect(h, &mut r) }.ok()?;
            let area = i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
            (area >= 200 * 200).then_some((h, area))
        })
        .max_by_key(|&(_, area)| area)
        .map(|(h, _)| h)
}

pub fn hwnd_of(handle: &impl raw_window_handle::HasWindowHandle) -> Option<HWND> {
    match handle.window_handle().ok()?.as_raw() {
        raw_window_handle::RawWindowHandle::Win32(w) => {
            Some(HWND(w.hwnd.get() as *mut core::ffi::c_void))
        }
        _ => None,
    }
}

pub fn foreground_pid() -> u32 {
    // SAFETY: plain query.
    pid_of(unsafe { GetForegroundWindow() })
}

/// Returns whether `hwnd` ended up in the foreground.
pub fn bring_to_front(hwnd: HWND) -> bool {
    let pid = pid_of(hwnd);
    for _ in 0..5 {
        // SAFETY: window calls on a handle that may have died; failures are tolerated.
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            // Windows only lets the process that received the last input steal focus;
            // a synthetic Alt tap satisfies that rule.
            input::tap_alt();
            let _ = SetForegroundWindow(hwnd);
        }
        std::thread::sleep(Duration::from_millis(200));
        if foreground_pid() == pid {
            return true;
        }
    }
    false
}

/// Excludes `hwnd` from screen capture and streaming; it stays visible locally.
pub fn set_capture_hidden(hwnd: HWND, hidden: bool) -> bool {
    let affinity = if hidden {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    // SAFETY: plain call on our own top-level window.
    unsafe { SetWindowDisplayAffinity(hwnd, affinity) }.is_ok()
}

/// Caption, text and border colors only apply on Windows 11; older versions
/// just get dark or light mode.
pub fn style_title_bar(hwnd: HWND, dark: bool, caption: [u8; 3], text: [u8; 3], border: [u8; 3]) {
    use windows::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DwmSetWindowAttribute,
    };
    let colorref = |c: [u8; 3]| u32::from(c[0]) | (u32::from(c[1]) << 8) | (u32::from(c[2]) << 16);
    let set = |attr, value: u32| {
        // SAFETY: value lives for the call; attributes unsupported by older Windows just fail.
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attr,
                (&value as *const u32).cast(),
                size_of::<u32>() as u32,
            )
        };
    };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(dark));
    set(DWMWA_CAPTION_COLOR, colorref(caption));
    set(DWMWA_TEXT_COLOR, colorref(text));
    set(DWMWA_BORDER_COLOR, colorref(border));
}
