use std::io::Write;
use std::path::{Path, PathBuf};

/// Distinct from other tools that use `%APPDATA%\RiotAccountManager`.
const APP_DIR: &str = "Riot Account Manager";
/// Folder used by early builds of this app (shared with an unrelated tool's files).
const LEGACY_DIR: &str = "RiotAccountManager";
const VAULT_FORMAT_MARKER: &str = "riot-account-manager-vault";

fn appdata() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn data_dir() -> PathBuf {
    let dir = appdata().join(APP_DIR);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// `%ProgramData%\Riot Games`, where Riot keeps install records and metadata.
pub fn riot_program_data() -> PathBuf {
    std::env::var_os("ProgramData")
        .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from)
        .join("Riot Games")
}

/// One-time copy of an early build's vault. Only files with our format marker
/// are taken, since the old folder is shared with another tool.
pub fn migrate_legacy_vault() {
    let target = vault_file();
    if target.exists() {
        return;
    }
    let legacy = appdata().join(LEGACY_DIR).join("vault.json");
    if let Ok(bytes) = std::fs::read(&legacy)
        && String::from_utf8_lossy(&bytes).contains(VAULT_FORMAT_MARKER)
    {
        let _ = write_atomic(&target, &bytes);
    }
}

pub fn vault_file() -> PathBuf {
    data_dir().join("vault.json")
}

pub fn settings_file() -> PathBuf {
    data_dir().join("settings.json")
}

/// Temp file, fsync, rename: a crash can't leave a half-written file behind.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}
