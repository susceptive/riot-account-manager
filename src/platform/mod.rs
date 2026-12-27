pub mod autostart;
pub mod dpapi;
pub mod elevation;
pub mod hotkey;
pub mod input;
pub mod process;
pub mod single_instance;
pub mod uia;
pub mod uninstall_entry;
pub mod window;

use windows::Win32::Globalization::GetUserDefaultLocaleName;

/// Windows display locale as a BCP-47 tag, e.g. `tr-TR`.
pub fn user_locale() -> String {
    let mut buf = [0u16; 85];
    // SAFETY: buffer is LOCALE_NAME_MAX_LENGTH wide.
    let n = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if n <= 1 {
        return "en-US".into();
    }
    String::from_utf16_lossy(&buf[..(n - 1) as usize])
}

/// UTF-16 buffer filled by a Win32 call, up to its first NUL.
fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}
