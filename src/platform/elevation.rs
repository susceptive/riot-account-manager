//! Windows blocks keystrokes and UI Automation from a normal process into an
//! elevated one, so when Riot Client runs as administrator this app must too.

use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

pub fn is_elevated() -> bool {
    // SAFETY: token handle is closed below; output buffer matches TOKEN_ELEVATION's size.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut info = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut info as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && info.TokenIsElevated != 0
    }
}

fn compat_layers(root: HKEY, exe: &HSTRING) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: buffer and size describe the same writable region.
    let status = unsafe {
        RegGetValueW(
            root,
            w!(r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers"),
            exe,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then(|| super::from_wide(&buf))
}

/// Whether `exe` has the "Run this program as an administrator" compatibility
/// flag set (per user or machine-wide).
pub fn exe_forced_admin(exe: &Path) -> bool {
    let normalized = HSTRING::from(exe.to_string_lossy().replace('/', "\\").as_str());
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .filter_map(|root| compat_layers(root, &normalized))
        .any(|layers| {
            layers
                .split_whitespace()
                .any(|l| l.eq_ignore_ascii_case("RUNASADMIN"))
        })
}

/// Relaunches through the UAC prompt. False if the user declined or the launch failed.
pub fn relaunch_elevated(args: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    // SAFETY: all strings are valid null-terminated HSTRINGs for the call's duration.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            &HSTRING::from(exe.as_os_str()),
            &HSTRING::from(args),
            None,
            SW_SHOWNORMAL,
        )
    };
    result.0 as isize > 32
}
