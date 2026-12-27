//! Copies League of Legends settings (key bindings and in-game options) from
//! one account to others.
//!
//! Riot keeps them per account on its servers and restores them at sign-in, so
//! editing League's config files doesn't last. They are read and written
//! through League Client's own API instead, which only serves the account that
//! is signed in: a background thread saves the settings of every account seen
//! in League Client, and a transfer waits until its target shows up there.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::platform::{process, window};
use crate::riot_api::RiotApi;

const REFRESH: Duration = Duration::from_secs(5);

/// Section -> setting -> value, as League Client serves them.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct LolSettings {
    pub game: Value,
    pub input: Value,
}

#[derive(Serialize, Deserialize)]
struct Pending {
    account: u64,
    /// Learned at the account's first sign-in through this app.
    puuid: Option<String>,
    settings: LolSettings,
}

#[derive(Default, Serialize, Deserialize)]
struct Store {
    /// PUUID -> settings last seen in League Client.
    saved: BTreeMap<String, LolSettings>,
    pending: Vec<Pending>,
}

impl Store {
    /// Replaces whatever was still waiting for the same targets.
    fn queue(&mut self, source: &str, targets: Vec<(u64, Option<String>)>) {
        let Some(settings) = self.saved.get(source).cloned() else {
            return;
        };
        for (account, puuid) in targets {
            self.pending.retain(|p| p.account != account);
            self.pending.push(Pending {
                account,
                puuid,
                settings: settings.clone(),
            });
        }
    }

    /// The newest transfer waiting for this player.
    fn due(&self, puuid: &str) -> Option<LolSettings> {
        self.pending
            .iter()
            .rfind(|p| p.puuid.as_deref() == Some(puuid))
            .map(|p| p.settings.clone())
    }

    /// `settings` reached the player; returns the accounts this finishes. A
    /// transfer queued in the meantime keeps waiting.
    fn applied(&mut self, puuid: &str, settings: LolSettings) -> Vec<u64> {
        if self.due(puuid).as_ref() != Some(&settings) {
            return Vec::new();
        }
        let done = self
            .pending
            .extract_if(.., |p| p.puuid.as_deref() == Some(puuid))
            .map(|p| p.account)
            .collect();
        self.saved.insert(puuid.to_owned(), settings);
        done
    }
}

fn file() -> PathBuf {
    crate::paths::data_dir().join("lol-settings.json")
}

pub struct Transfers {
    store: Arc<Mutex<Store>>,
    /// Accounts whose transfer just finished.
    pub finished: Receiver<u64>,
}

fn lock(store: &Mutex<Store>) -> MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(|e| e.into_inner())
}

fn write(store: &Store) {
    if let Ok(json) = serde_json::to_vec(store) {
        let _ = crate::paths::write_atomic(&file(), &json);
    }
}

impl Transfers {
    /// `notify` runs when a transfer finishes.
    pub fn start(notify: impl Fn() + Send + 'static) -> Self {
        let store: Store = std::fs::read(file())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let store = Arc::new(Mutex::new(store));
        let (tx, finished) = channel();
        let shared = store.clone();
        std::thread::spawn(move || {
            loop {
                sync(&shared, &tx, &notify);
                std::thread::sleep(REFRESH);
            }
        });
        Self { store, finished }
    }

    /// Whether this player's settings are known and can be copied.
    pub fn has_saved(&self, puuid: &str) -> bool {
        lock(&self.store).saved.contains_key(puuid)
    }

    /// Accounts whose transfer still waits.
    pub fn waiting(&self) -> Vec<u64> {
        lock(&self.store)
            .pending
            .iter()
            .map(|p| p.account)
            .collect()
    }

    pub fn queue(&self, source: &str, targets: Vec<(u64, Option<String>)>) {
        self.change(|s| s.queue(source, targets));
    }

    /// `account` signed in as the player `puuid`.
    pub fn identify(&self, account: u64, puuid: &str) {
        let mut store = lock(&self.store);
        let mut changed = false;
        for p in store.pending.iter_mut().filter(|p| p.account == account) {
            if p.puuid.as_deref() != Some(puuid) {
                p.puuid = Some(puuid.to_owned());
                changed = true;
            }
        }
        if changed {
            write(&store);
        }
    }

    pub fn cancel(&self, account: u64) {
        self.change(|s| s.pending.retain(|p| p.account != account));
    }

    pub fn cancel_all(&self) {
        self.change(|s| s.pending.clear());
    }

    /// Drops everything, for a vault reset.
    pub fn clear(&self) {
        self.change(|s| *s = Store::default());
    }

    pub fn forget_player(&self, puuid: &str) {
        self.change(|s| {
            s.saved.remove(puuid);
        });
    }

    fn change(&self, f: impl FnOnce(&mut Store)) {
        let mut store = lock(&self.store);
        f(&mut store);
        write(&store);
    }
}

/// A match writes its settings back when it ends, so nothing is applied from
/// queue to post-game stats.
fn can_apply(phase: Option<&str>) -> bool {
    matches!(phase, Some("None" | "Lobby" | "EndOfGame"))
        && !window::has_window(&process::pids_named(&["League of Legends.exe"]))
}

fn sync(store: &Mutex<Store>, finished: &Sender<u64>, notify: &impl Fn()) {
    let Some(api) = RiotApi::league_client() else {
        return;
    };
    let Some(puuid) = api.league_player() else {
        return;
    };
    let (due, known) = {
        let store = lock(store);
        (store.due(&puuid), store.saved.contains_key(&puuid))
    };
    if due.is_some() || known {
        // Settings can't change here during a match; leave the client alone.
        if !can_apply(api.gameflow_phase().as_deref()) {
            return;
        }
    }
    let Some(current) = api.lol_settings() else {
        return;
    };
    match due {
        Some(settings) => {
            if !api.apply_lol_settings(&settings) {
                return;
            }
            let done = {
                let mut store = lock(store);
                let done = store.applied(&puuid, settings);
                write(&store);
                done
            };
            for account in done {
                let _ = finished.send(account);
            }
            notify();
        }
        None => {
            let mut store = lock(store);
            if store.saved.get(&puuid) != Some(&current) {
                store.saved.insert(puuid, current);
                write(&store);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn settings(key: &str) -> LolSettings {
        LolSettings {
            game: json!({ "HUD": { "MinimapScale": 1.5 } }),
            input: json!({ "GameEvents": { "evtCastSpell1": key } }),
        }
    }

    fn store() -> Store {
        Store {
            saved: BTreeMap::from([
                ("main".into(), settings("[q]")),
                ("smurf".into(), settings("[a]")),
            ]),
            pending: Vec::new(),
        }
    }

    #[test]
    fn transfer_reaches_only_its_target() {
        let mut s = store();
        s.queue("main", vec![(2, Some("smurf".into())), (3, None)]);
        assert_eq!(s.due("main"), None);
        assert_eq!(s.due("smurf"), Some(settings("[q]")));

        assert_eq!(s.applied("smurf", settings("[q]")), [2]);
        assert_eq!(s.saved["smurf"], settings("[q]"));
        assert_eq!(s.due("smurf"), None);
        // Never signed in through the app: keeps waiting.
        assert_eq!(s.pending.len(), 1);
        assert_eq!(s.pending[0].account, 3);
    }

    #[test]
    fn newer_transfer_replaces_a_waiting_one() {
        let mut s = store();
        s.saved.insert("other".into(), settings("[z]"));
        s.queue("main", vec![(2, Some("smurf".into()))]);
        s.queue("other", vec![(2, Some("smurf".into()))]);
        assert_eq!(s.pending.len(), 1);
        // The first one was already being written when the second was queued.
        assert!(s.applied("smurf", settings("[q]")).is_empty());
        assert_eq!(s.due("smurf"), Some(settings("[z]")));
    }

    #[test]
    fn later_changes_to_the_source_do_not_alter_a_waiting_transfer() {
        let mut s = store();
        s.queue("main", vec![(2, Some("smurf".into()))]);
        s.saved.insert("main".into(), settings("[x]"));
        assert_eq!(s.due("smurf"), Some(settings("[q]")));
    }
}
