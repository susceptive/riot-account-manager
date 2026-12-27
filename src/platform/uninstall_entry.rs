//! The installer's entry in Windows' list of installed apps. Updates replace
//! the exe without running the installer, so the version shown there (and
//! compared by winget) has to be brought along.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_REG_SZ, RegGetValueW,
    RegSetKeyValueW,
};
use windows::core::{HSTRING, PCWSTR, w};

/// `AppId` in `installer/setup.iss` plus Inno Setup's suffix.
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{6F3D2B8E-4C1A-4E7B-9A55-2D8C1F0B7E31}_is1";

fn read(root: HKEY, key: &HSTRING, name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    // SAFETY: buffer and size describe the same writable region.
    let status = unsafe {
        RegGetValueW(
            root,
            key,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then(|| super::from_wide(&buf))
}

/// Records `version` for the copy installed in `dir`. A portable copy has no
/// entry, and another installed copy keeps its own.
pub fn set_version(dir: &Path, version: &str) {
    let key = HSTRING::from(KEY);
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        // `components` ignores the trailing backslash Inno Setup writes.
        let ours = read(root, &key, w!("InstallLocation"))
            .is_some_and(|location| PathBuf::from(location).components().eq(dir.components()));
        if !ours {
            continue;
        }
        let value: Vec<u16> = version.encode_utf16().chain([0]).collect();
        // SAFETY: `value` is NUL-terminated and outlives the call.
        unsafe {
            let _ = RegSetKeyValueW(
                root,
                &key,
                w!("DisplayVersion"),
                REG_SZ.0,
                Some(value.as_ptr().cast()),
                size_of_val(value.as_slice()) as u32,
            );
        }
    }
}
