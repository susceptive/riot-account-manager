//! Non-secret preferences, readable before the vault is unlocked.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    /// Locale code from [`crate::i18n::LANGUAGES`]; `None` follows Windows.
    #[serde(default)]
    pub language: Option<String>,
    /// Manual override for `RiotClientServices.exe`; `None` auto-detects.
    #[serde(default)]
    pub riot_client_path: Option<String>,
    /// Minutes of inactivity before the vault locks itself; 0 disables.
    #[serde(default = "default_auto_lock")]
    pub auto_lock_minutes: u32,
    /// Hides usernames and reveal buttons and keeps the window out of captures.
    /// `None` until the user has answered the first-run question.
    #[serde(default)]
    pub streamer_mode: Option<bool>,
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// Ask "stay in tray or quit?" when the window's close button is pressed;
    /// when off, `close_to_tray` decides silently.
    #[serde(default = "default_true")]
    pub ask_on_close: bool,
    /// Download new versions in the background and install them silently when
    /// the app is idle; when off, the banner's "Update now" does it.
    #[serde(default = "default_true")]
    pub auto_update: bool,
    #[serde(default)]
    pub light_theme: bool,
    /// Account id -> global shortcut ("Ctrl+Alt+1"). Kept here rather than in
    /// the vault so shortcuts can be registered while it is locked; holds no
    /// names or credentials. Unparsable entries are ignored.
    #[serde(default)]
    pub hotkeys: BTreeMap<u64, String>,
}

fn default_true() -> bool {
    true
}

fn default_auto_lock() -> u32 {
    10
}

impl Settings {
    /// Falls back to the serde defaults if the file is missing or unreadable.
    pub fn load() -> Self {
        std::fs::read(crate::paths::settings_file())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| {
                serde_json::from_slice(b"{}").expect("every field has a serde default")
            })
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = crate::paths::write_atomic(&crate::paths::settings_file(), &json);
        }
    }
}
