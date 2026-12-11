//! Whether each game is installed and up to date, refreshed in the background.
//!
//! Uses Riot Client's patch state when the client is running, else the install
//! metadata under `%ProgramData%\Riot Games\Metadata\<product>.<patchline>\`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::games::{GAMES, Game};
use crate::riot_api::RiotApi;

const REFRESH: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Availability {
    Ready,
    NeedsUpdate,
    NotInstalled,
}

pub type Snapshot = HashMap<&'static str, Availability>;

fn metadata_dir(game: &Game) -> PathBuf {
    crate::paths::riot_program_data()
        .join("Metadata")
        .join(format!("{}.{}", game.product, game.patchline))
}

/// From `product_install_full_path` in the product settings.
pub fn install_dir(game: &Game) -> Option<PathBuf> {
    let stem = format!("{}.{}", game.product, game.patchline);
    let yaml =
        std::fs::read_to_string(metadata_dir(game).join(format!("{stem}.product_settings.yaml")))
            .ok()?;
    yaml.lines().find_map(|line| {
        let value = line.trim().strip_prefix("product_install_full_path:")?;
        let path = value.trim().trim_matches('"');
        (!path.is_empty()).then(|| PathBuf::from(path))
    })
}

fn from_metadata(game: &Game) -> Availability {
    let dir = metadata_dir(game);
    let stem = format!("{}.{}", game.product, game.patchline);
    if !dir.join(format!("{stem}.ok")).is_file() {
        return Availability::NotInstalled;
    }
    let update = std::fs::read(dir.join(format!("{stem}.update-status.json")))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("status").cloned());
    let flag = |k: &str| {
        update
            .as_ref()
            .and_then(|s| s.get(k))
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    };
    if flag("updateAvailable") || flag("updateRequired") {
        Availability::NeedsUpdate
    } else {
        Availability::Ready
    }
}

/// Riot Client patch state (`PatchProxyState` in the client's `/help` schema)
/// -> availability; `None` for transient states that say nothing about the
/// installed build.
///
/// Grouped as Riot Client's own Play button reads them (its UI bundle switches
/// on the same field): `NotInstalled` shows Install, `OutOfDate` / `Paused` /
/// `NeedsRepair` show Update, `Updating` / `Repairing` / `DependencyUpdate`
/// are a patch in progress. Unlisted states (`StatusError`, future ones) count
/// as an update so a launch never presses Play into them.
pub fn from_patch_state(state: &str) -> Option<Availability> {
    match state {
        "UpToDate" => Some(Availability::Ready),
        "NotInstalled" => Some(Availability::NotInstalled),
        "CheckingForUpdate" | "Initializing" | "Unknown" => None,
        _ => Some(Availability::NeedsUpdate),
    }
}

fn check(game: &Game, api: Option<&RiotApi>) -> Availability {
    api.and_then(|a| a.patch_state(game.product, game.patchline))
        .as_deref()
        .and_then(from_patch_state)
        .unwrap_or_else(|| from_metadata(game))
}

pub fn snapshot() -> Snapshot {
    let api = RiotApi::from_lockfile();
    GAMES
        .iter()
        .map(|g| (g.id, check(g, api.as_ref())))
        .collect()
}

/// `notify` runs after each change.
pub fn watch(notify: impl Fn() + Send + 'static) -> Arc<Mutex<Snapshot>> {
    let shared = Arc::new(Mutex::new(Snapshot::new()));
    let out = shared.clone();
    std::thread::spawn(move || {
        loop {
            let next = snapshot();
            let changed = {
                let mut cur = shared.lock().unwrap_or_else(|e| e.into_inner());
                let changed = *cur != next;
                *cur = next;
                changed
            };
            if changed {
                notify();
            }
            std::thread::sleep(REFRESH);
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_states_map_to_what_the_play_button_needs() {
        assert_eq!(from_patch_state("UpToDate"), Some(Availability::Ready));
        assert_eq!(
            from_patch_state("NotInstalled"),
            Some(Availability::NotInstalled)
        );
        for state in [
            "OutOfDate",
            "Paused",
            "NeedsRepair",
            "Updating",
            "Repairing",
            "DependencyUpdate",
            "StatusError",
        ] {
            assert_eq!(
                from_patch_state(state),
                Some(Availability::NeedsUpdate),
                "{state}"
            );
        }
        for state in ["CheckingForUpdate", "Initializing", "Unknown"] {
            assert_eq!(from_patch_state(state), None, "{state}");
        }
    }
}
