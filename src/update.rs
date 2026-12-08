//! Updates from GitHub releases: the latest release's installer is downloaded,
//! checked against the SHA-256 GitHub publishes for it and run silently.

use std::path::PathBuf;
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

/// Downloads and verifies the installer, then starts it. The app should quit
/// right after so the installer can replace it. `/SILENT` (rather than
/// `/VERYSILENT`) is what makes the installer start the new version when done.
pub fn install(release: &Release) -> Result<(), String> {
    Command::new(download(release)?)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
        .spawn()
        .map(drop)
        .map_err(|e| e.to_string())
}

fn download(release: &Release) -> Result<PathBuf, String> {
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
    use super::is_newer;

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
