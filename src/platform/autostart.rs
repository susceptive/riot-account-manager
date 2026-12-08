//! "Start with Windows" via a Task Scheduler logon task.
//!
//! The app always runs as administrator, and Windows skips elevated programs
//! under the `Run` registry key at sign-in. A logon task with highest
//! privileges starts it elevated without a UAC prompt.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteKeyValueW};
use windows::core::w;

const TASK: &str = "Riot Account Manager";
/// Passed by the logon task so the app starts quietly in the tray.
pub const TRAY_ARG: &str = "--tray";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn schtasks(args: &[&str]) -> Option<std::process::Output> {
    Command::new("schtasks.exe")
        .args(args)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
}

fn command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\" {TRAY_ARG}", exe.display()))
}

/// Only checks that the task exists. schtasks prints its XML in the console
/// code page, which mangles non-ASCII paths, so [`refresh`] re-points the task
/// instead of comparing paths.
pub fn is_enabled() -> bool {
    schtasks(&["/Query", "/TN", TASK]).is_some_and(|o| o.status.success())
}

/// On failure the error is schtasks' stderr.
pub fn set_enabled(on: bool) -> Result<(), String> {
    remove_legacy_run_entry();
    let output = if on {
        let cmd = command().ok_or("current executable path unavailable")?;
        schtasks(&[
            "/Create", "/TN", TASK, "/TR", &cmd, "/SC", "ONLOGON", "/RL", "HIGHEST", "/F",
        ])
    } else {
        if !is_enabled() {
            return Ok(());
        }
        schtasks(&["/Delete", "/TN", TASK, "/F"])
    };
    match output {
        Some(o) if o.status.success() => Ok(()),
        Some(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_owned()),
        None => Err("schtasks.exe could not be started".into()),
    }
}

/// Re-points an existing task at this exe in case it was moved.
pub fn refresh() {
    if is_enabled() {
        let _ = set_enabled(true);
    }
}

/// Early builds registered a `Run` key entry, which cannot start an elevated app.
fn remove_legacy_run_entry() {
    // SAFETY: registry call with valid, null-terminated strings; a missing value is fine.
    unsafe {
        let _ = RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            w!("Riot Account Manager"),
        );
    }
}
