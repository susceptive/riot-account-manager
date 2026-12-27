//! Updates from GitHub releases, without an installer: the new exe is
//! downloaded next to the running one, swapped in and started.
//!
//! Only releases published by [`PUBLISHER_ID`] count, and the download must
//! match the SHA-256 fingerprint GitHub recorded when that account uploaded
//! it. Neither check can be turned off.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::http::{self, Tls};
use crate::platform::{autostart, uninstall_entry};

const REPO: &str = "susceptive/riot-account-manager";
/// GitHub account `susceptive`. The number stays with the account, while a
/// login given up by its owner can be registered by someone else.
const PUBLISHER_ID: u64 = 31_553_347;
/// Release asset with the bare exe; the installer next to it is for new
/// installs and for versions up to 0.2.13, which update through it.
const ASSET: &str = "RiotAccountManager.exe";
const INSTALLER_PREFIX: &str = "RiotAccountManager-Setup-";

/// Passed, followed by its version, to the exe an update just installed.
pub const UPDATED_ARG: &str = "--updated";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub size: u64,
    url: String,
    sha256: String,
}

fn version_parts(v: &str) -> Option<(u32, u32, u32)> {
    let mut parts = v.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    Some((
        parts.next()??,
        parts.next()??,
        parts.next().unwrap_or(Some(0))?,
    ))
}

fn is_newer(candidate: &str, current: &str) -> bool {
    matches!(
        (version_parts(candidate), version_parts(current)),
        (Some(a), Some(b)) if a > b
    )
}

fn get(host: &str, path: &str, timeout_ms: u32, received: impl FnMut(usize)) -> Option<Vec<u8>> {
    let (status, body) = http::send_with_progress(
        &http::Request {
            host,
            port: 443,
            tls: Tls::On,
            verb: "GET",
            path,
            headers: "User-Agent: RiotAccountManager\r\nAccept: application/vnd.github+json\r\n",
            body: &[],
            timeout_ms,
        },
        received,
    )?;
    (status == 200).then_some(body)
}

/// The latest release, if it is ours and newer than this build. The version
/// this process was just updated to is skipped: a release whose exe reports an
/// older version than its tag would otherwise be installed over and over.
pub fn available() -> Option<Release> {
    let body = get(
        "api.github.com",
        &format!("/repos/{REPO}/releases/latest"),
        5_000,
        |_| {},
    )?;
    let installed = std::env::args().skip_while(|a| a != UPDATED_ARG).nth(1);
    trusted(&serde_json::from_slice(&body).ok()?).filter(|r| {
        is_newer(&r.version, env!("CARGO_PKG_VERSION")) && Some(&r.version) != installed.as_ref()
    })
}

/// `None` unless both the release and its exe come from [`PUBLISHER_ID`].
fn trusted(release: &Value) -> Option<Release> {
    let by_publisher = |v: &Value, role: &str| {
        v.get(role)?
            .get("id")?
            .as_u64()
            .filter(|&id| id == PUBLISHER_ID)
    };
    by_publisher(release, "author")?;
    let asset = release
        .get("assets")?
        .as_array()?
        .iter()
        .find(|a| a.get("name").and_then(Value::as_str) == Some(ASSET))?;
    by_publisher(asset, "uploader")?;
    let url = asset.get("browser_download_url")?.as_str()?;
    if !url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) {
        return None;
    }
    Some(Release {
        version: release
            .get("tag_name")?
            .as_str()?
            .trim_start_matches('v')
            .to_owned(),
        size: asset.get("size")?.as_u64()?,
        url: url.to_owned(),
        sha256: asset
            .get("digest")?
            .as_str()?
            .strip_prefix("sha256:")?
            .to_ascii_lowercase(),
    })
}

/// The running exe, where an update waits and where the replaced exe goes.
/// All in one folder: the swap is then two renames, and in Program Files the
/// checked download can't be tampered with before it runs.
struct Files {
    exe: PathBuf,
    new: PathBuf,
    old: PathBuf,
}

impl Files {
    fn of(exe: PathBuf) -> Self {
        Self {
            new: exe.with_extension("new"),
            old: exe.with_extension("old"),
            exe,
        }
    }

    fn current() -> Result<Self, String> {
        std::env::current_exe()
            .map(Self::of)
            .map_err(|e| e.to_string())
    }

    /// Windows lets a running exe be renamed, not overwritten.
    fn swap_in(&self) -> std::io::Result<()> {
        let _ = std::fs::remove_file(&self.old);
        std::fs::rename(&self.exe, &self.old)?;
        std::fs::rename(&self.new, &self.exe).inspect_err(|_| {
            let _ = std::fs::rename(&self.old, &self.exe);
        })
    }

    fn swap_back(&self) {
        if std::fs::remove_file(&self.exe).is_ok() {
            let _ = std::fs::rename(&self.old, &self.exe);
        }
    }
}

/// Downloads the release's exe, checks its fingerprint and leaves it ready for
/// [`install`]. `received` follows the bytes that arrived.
pub fn download(release: &Release, received: &AtomicU64) -> Result<(), String> {
    let (host, path) = release
        .url
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .ok_or("unexpected download URL")?;
    let bytes = get(host, &format!("/{path}"), 30_000, |n| {
        received.store(n as u64, Ordering::Relaxed);
    })
    .ok_or("download failed")?;
    if !has_fingerprint(&bytes, &release.sha256) {
        return Err("the download doesn't match the publisher's fingerprint".into());
    }
    std::fs::write(Files::current()?.new, &bytes).map_err(|e| e.to_string())
}

fn has_fingerprint(bytes: &[u8], sha256: &str) -> bool {
    let digest: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    digest == sha256
}

/// Puts the downloaded exe in place of this one and starts it, hidden in the
/// tray if `tray`. The app must quit right after: the new one waits for it.
pub fn install(release: &Release, tray: bool) -> Result<(), String> {
    let files = Files::current()?;
    files.swap_in().map_err(|e| e.to_string())?;
    Command::new(&files.exe)
        .args([UPDATED_ARG, &release.version])
        .args(tray.then_some(autostart::TRAY_ARG))
        .spawn()
        .map_err(|e| {
            files.swap_back();
            e.to_string()
        })?;
    if let Some(dir) = files.exe.parent() {
        uninstall_entry::set_version(dir, &release.version);
    }
    Ok(())
}

/// Deletes what earlier updates left behind: the replaced exe, an update that
/// was never installed, and installers downloaded by versions up to 0.2.13.
pub fn remove_leftovers() {
    if let Ok(files) = Files::current() {
        let _ = std::fs::remove_file(&files.new);
        // The replaced exe can't be deleted until its process is gone.
        for _ in 0..10 {
            let _ = std::fs::remove_file(&files.old);
            if !files.old.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_some_and(is_installer_name)
            && entry.file_type().is_ok_and(|t| t.is_file())
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn is_installer_name(name: &str) -> bool {
    name.strip_prefix(INSTALLER_PREFIX)
        .and_then(|rest| rest.strip_suffix(".exe"))
        .is_some_and(|version| !version.is_empty())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn release() -> Value {
        json!({
            "tag_name": "v0.3.0",
            "author": { "login": "susceptive", "id": PUBLISHER_ID },
            "assets": [
                { "name": "RiotAccountManager-Setup-0.3.0.exe" },
                {
                    "name": ASSET,
                    "size": 10,
                    "digest": "sha256:AB12",
                    "uploader": { "login": "susceptive", "id": PUBLISHER_ID },
                    "browser_download_url":
                        format!("https://github.com/{REPO}/releases/download/v0.3.0/{ASSET}"),
                },
            ],
        })
    }

    #[test]
    fn only_the_publishers_own_exe_is_trusted() {
        let ok = trusted(&release()).unwrap();
        assert_eq!((ok.version.as_str(), ok.sha256.as_str()), ("0.3.0", "ab12"));

        let refused = |change: fn(&mut Value)| {
            let mut r = release();
            change(&mut r);
            trusted(&r).is_none()
        };
        // Same login, other account.
        assert!(refused(|r| r["author"]["id"] = 1.into()));
        assert!(refused(|r| r["assets"][1]["uploader"]["id"] = 1.into()));
        assert!(refused(|r| r["author"] = Value::Null));
        assert!(refused(|r| r["assets"][1]["digest"] = Value::Null));
        assert!(refused(|r| {
            r["assets"][1]["browser_download_url"] =
                format!("https://github.com/someone/else/releases/download/v1/{ASSET}").into();
        }));
        // Installer only.
        assert!(refused(|r| drop(r["assets"].as_array_mut().unwrap().pop())));
    }

    #[test]
    fn altered_download_is_refused() {
        // SHA-256 of "abc".
        let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(has_fingerprint(b"abc", sha));
        assert!(!has_fingerprint(b"abd", sha));
    }

    #[test]
    fn swap_replaces_the_exe_and_can_be_undone() {
        let dir = std::env::temp_dir().join(format!("riot-acc-swap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = Files::of(dir.join("App.exe"));
        let exe = || std::fs::read_to_string(&files.exe).unwrap();

        std::fs::write(&files.exe, "one").unwrap();
        // No download there: the exe must stay.
        assert!(files.swap_in().is_err());
        assert_eq!(exe(), "one");

        std::fs::write(&files.new, "two").unwrap();
        // Left behind by an earlier update.
        std::fs::write(&files.old, "zero").unwrap();
        files.swap_in().unwrap();
        assert_eq!(exe(), "two");
        files.swap_back();
        assert_eq!(exe(), "one");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn leftover_cleanup_only_matches_our_installers() {
        assert!(is_installer_name("RiotAccountManager-Setup-0.2.7.exe"));
        assert!(!is_installer_name("RiotAccountManager-Setup-.exe"));
        assert!(!is_installer_name("RiotAccountManager-Setup-0.2.7.exe.log"));
        assert!(!is_installer_name("RiotAccountManager.exe"));
        assert!(!is_installer_name("Other-Setup-0.2.7.exe"));
    }

    #[test]
    fn compares_versions_numerically() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v0.10.0", "0.9.3"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("beta", "0.1.0"));
    }
}
