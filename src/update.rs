//! Updates from GitHub releases: the latest release's installer is downloaded,
//! checked against the SHA-256 GitHub publishes for it and run silently.

use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::http::{self, Tls};

const REPO: &str = "susceptive/riot-account-manager";
const INSTALLER_PREFIX: &str = "RiotAccountManager-Setup-";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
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

fn get(host: &str, path: &str, timeout_ms: u32) -> Option<Vec<u8>> {
    let (status, body) = http::send(&http::Request {
        host,
        port: 443,
        tls: Tls::On,
        verb: "GET",
        path,
        headers: "User-Agent: RiotAccountManager\r\nAccept: application/vnd.github+json\r\n",
        body: &[],
        timeout_ms,
    })?;
    (status == 200).then_some(body)
}

/// The latest release, if it is newer than this build and ships an installer.
pub fn available() -> Option<Release> {
    latest().filter(|r| is_newer(&r.version, env!("CARGO_PKG_VERSION")))
}

fn latest() -> Option<Release> {
    let body = get(
        "api.github.com",
        &format!("/repos/{REPO}/releases/latest"),
        10_000,
    )?;
    let release: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let version = release.get("tag_name")?.as_str()?.trim_start_matches('v');
    let asset = release.get("assets")?.as_array()?.iter().find(|a| {
        a.get("name")
            .and_then(|n| n.as_str())
            .is_some_and(|n| n.starts_with(INSTALLER_PREFIX) && n.ends_with(".exe"))
    })?;
    Some(Release {
        version: version.to_owned(),
        url: asset.get("browser_download_url")?.as_str()?.to_owned(),
        sha256: asset
            .get("digest")?
            .as_str()?
            .strip_prefix("sha256:")?
            .to_ascii_lowercase(),
    })
}

/// How a downloaded installer runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Install {
    /// "Update now": Setup's progress window, no questions.
    Progress,
    /// Automatic update: no window at all. `tray` restarts the new version
    /// hidden in the tray, as the old one was.
    Silent { tray: bool },
}

/// Starts a downloaded installer. The app must quit right after: the installer
/// replaces the running exe and then starts the new version itself.
///
/// `/UPDATER` asks it for that restart (`installer/setup.iss`); winget's plain
/// `/VERYSILENT` must not start the app. Installers from before `/UPDATER`
/// restarted on `/SILENT` alone, which the newer ones still honor.
pub fn install(installer: &Path, mode: Install) -> Result<(), String> {
    let args: &[&str] = match mode {
        Install::Progress => &["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATER"],
        Install::Silent { tray: false } => {
            &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/UPDATER"]
        }
        Install::Silent { tray: true } => &[
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/UPDATER",
            "/TRAY",
        ],
    };
    Command::new(installer)
        .args(args)
        .spawn()
        .map(drop)
        .map_err(|e| e.to_string())
}

/// Deletes installers left in the temp folder by earlier updates. One still
/// running (the update that just started this copy) is in use and stays until
/// the next start.
pub fn remove_leftovers() {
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

/// Names written by [`download`], by this and earlier versions.
fn is_installer_name(name: &str) -> bool {
    name.strip_prefix(INSTALLER_PREFIX)
        .and_then(|rest| rest.strip_suffix(".exe"))
        .is_some_and(|version| !version.is_empty())
}

/// Downloads the release's installer to the temp folder and checks it against
/// the release checksum.
pub fn download(release: &Release) -> Result<PathBuf, String> {
    let rest = release
        .url
        .strip_prefix("https://")
        .ok_or("unexpected download URL")?;
    let (host, path) = rest.split_once('/').ok_or("unexpected download URL")?;
    let bytes = get(host, &format!("/{path}"), 30_000).ok_or("download failed")?;
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if digest != release.sha256 {
        return Err("downloaded file does not match the release checksum".into());
    }
    let file = std::env::temp_dir().join(format!("{INSTALLER_PREFIX}{}.exe", release.version));
    std::fs::write(&file, &bytes).map_err(|e| e.to_string())?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::{is_installer_name, is_newer};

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
