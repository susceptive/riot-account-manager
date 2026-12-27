//! Copies League of Legends settings (key bindings and in-game options) from
//! one account to others.
//!
//! Riot keeps them per account on its servers and restores them at sign-in, so
//! editing League's config files doesn't last. They are read and written
//! through League Client's own API instead, which only serves the account that
//! is signed in: a background thread saves the settings of every account seen
//! in League Client, and a transfer waits until its target shows up there. What
//! was written is read back before a transfer counts as done, and the target's
//! previous settings are kept so it can be undone.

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
/// A transfer League Client keeps refusing or altering is given up after this
/// many writes, [`REFRESH`] apart.
const MAX_TRIES: u32 = 5;

/// Section -> setting -> value, as League Client serves them.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct LolSettings {
    pub game: Value,
    pub input: Value,
}

impl LolSettings {
    /// Whether `current` has every value of these settings that the client
    /// knows (its `schema` lists them; a game patch may have dropped some).
    pub fn reached(&self, current: &Self, schema: &Self) -> bool {
        let part = |want: &Value, current: &Value, schema: &Value| {
            let Some(sections) = schema.as_object() else {
                return false;
            };
            sections.iter().all(|(section, keys)| {
                keys.as_object().is_some_and(|keys| {
                    keys.keys().all(|key| {
                        let get = |v: &Value| v.get(section)?.get(key).cloned();
                        get(want).is_none_or(|w| get(current).is_some_and(|c| same(&w, &c)))
                    })
                })
            })
        };
        part(&self.game, &current.game, &schema.game)
            && part(&self.input, &current.input, &schema.input)
    }
}

/// The client keeps numbers in single precision.
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() < 1e-5,
        _ => a == b,
    }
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
    /// PUUID -> settings the last transfer replaced.
    #[serde(default)]
    previous: BTreeMap<String, LolSettings>,
}

impl Store {
    /// Replaces whatever was still waiting for the same targets.
    fn queue(&mut self, source: &str, targets: Vec<(u64, Option<String>)>) {
        let Some(settings) = self.saved.get(source).cloned() else {
            return;
        };
        for (account, puuid) in targets {
            self.wait_for(account, puuid, settings.clone());
        }
    }

    fn wait_for(&mut self, account: u64, puuid: Option<String>, settings: LolSettings) {
        self.pending.retain(|p| p.account != account);
        self.pending.push(Pending {
            account,
            puuid,
            settings,
        });
    }

    /// Queues the settings the last transfer to this player replaced.
    fn restore(&mut self, account: u64, puuid: &str) {
        if let Some(settings) = self.previous.get(puuid).cloned() {
            self.wait_for(account, Some(puuid.to_owned()), settings);
        }
    }

    /// The newest transfer waiting for this player.
    fn due(&self, puuid: &str) -> Option<LolSettings> {
        self.pending
            .iter()
            .rfind(|p| p.puuid.as_deref() == Some(puuid))
            .map(|p| p.settings.clone())
    }

    /// `settings` reached the player, or were given up on; returns the accounts
    /// this finishes. A transfer queued in the meantime keeps waiting.
    fn finish(&mut self, puuid: &str, settings: LolSettings, applied: bool) -> Vec<u64> {
        if self.due(puuid).as_ref() != Some(&settings) {
            return Vec::new();
        }
        let done = self
            .pending
            .extract_if(.., |p| p.puuid.as_deref() == Some(puuid))
            .map(|p| p.account)
            .collect();
        if applied {
            self.saved.insert(puuid.to_owned(), settings);
        }
        done
    }
}

fn file() -> PathBuf {
    crate::paths::data_dir().join("lol-settings.json")
}

pub struct Transfers {
    store: Arc<Mutex<Store>>,
    /// Accounts whose transfer just ended, and whether it succeeded.
    pub finished: Receiver<(u64, bool)>,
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
            let mut attempt = None;
            loop {
                sync(&shared, &mut attempt, &tx, &notify);
                std::thread::sleep(REFRESH);
            }
        });
        Self { store, finished }
    }

    /// Whether this player's settings are known and can be copied.
    pub fn has_saved(&self, puuid: &str) -> bool {
        lock(&self.store).saved.contains_key(puuid)
    }

    /// Whether a transfer to this player can be undone.
    pub fn has_previous(&self, puuid: &str) -> bool {
        lock(&self.store).previous.contains_key(puuid)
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

    pub fn restore(&self, account: u64, puuid: &str) {
        self.change(|s| s.restore(account, puuid));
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
            s.previous.remove(puuid);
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

/// Held while League Client is being read or written here, and while a launch
/// closes it: a request arriving in the middle of its shutdown, or a shutdown
/// in the middle of a write, must not happen.
static LEAGUE_IN_USE: Mutex<()> = Mutex::new(());

/// Lets a running read or write finish, then keeps this module away from
/// League Client until the guard is dropped.
pub fn pause() -> MutexGuard<'static, ()> {
    LEAGUE_IN_USE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes of one transfer to one player so far.
struct Attempt {
    puuid: String,
    settings: LolSettings,
    tries: u32,
}

fn sync(
    store: &Mutex<Store>,
    attempt: &mut Option<Attempt>,
    finished: &Sender<(u64, bool)>,
    notify: &impl Fn(),
) {
    let _in_use = pause();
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
            let tries = match attempt {
                Some(a) if a.puuid == puuid && a.settings == settings => {
                    a.tries += 1;
                    a.tries
                }
                _ => {
                    // First write: `current` is still the player's own.
                    let mut store = lock(store);
                    store.previous.insert(puuid.clone(), current);
                    write(&store);
                    *attempt = Some(Attempt {
                        puuid: puuid.clone(),
                        settings: settings.clone(),
                        tries: 1,
                    });
                    1
                }
            };
            let applied = api.apply_lol_settings(&settings) && api.has_lol_settings(&settings);
            if !applied && tries < MAX_TRIES {
                return;
            }
            *attempt = None;
            let done = {
                let mut store = lock(store);
                let done = store.finish(&puuid, settings, applied);
                write(&store);
                done
            };
            for account in done {
                let _ = finished.send((account, applied));
            }
            notify();
        }
        None => {
            if known && !api.voice_keys_settled(&current) {
                return;
            }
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
            ..Store::default()
        }
    }

    #[test]
    fn transfer_reaches_only_its_target() {
        let mut s = store();
        s.queue("main", vec![(2, Some("smurf".into())), (3, None)]);
        assert_eq!(s.due("main"), None);
        assert_eq!(s.due("smurf"), Some(settings("[q]")));

        assert_eq!(s.finish("smurf", settings("[q]"), true), [2]);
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
        assert!(s.finish("smurf", settings("[q]"), true).is_empty());
        assert_eq!(s.due("smurf"), Some(settings("[z]")));
    }

    #[test]
    fn transfer_can_be_undone_and_a_failed_one_is_not_recorded() {
        let mut s = store();
        s.previous.insert("smurf".into(), settings("[p]"));
        s.restore(2, "smurf");
        assert_eq!(s.due("smurf"), Some(settings("[p]")));
        // Nothing was ever transferred to this one.
        s.restore(1, "main");
        assert_eq!(s.due("main"), None);

        assert_eq!(s.finish("smurf", settings("[p]"), false), [2]);
        assert_eq!(s.due("smurf"), None);
        assert_eq!(s.saved["smurf"], settings("[a]"));
    }

    #[test]
    fn read_back_must_match_every_setting_the_client_knows() {
        let of = |game: Value| LolSettings {
            game,
            input: json!({}),
        };
        let schema = of(json!({ "HUD": { "Scale": {}, "Flip": {} } }));
        let want = of(json!({ "HUD": { "Scale": 0.6, "Flip": true, "Dropped": 1 } }));
        let reads = |v: Value| want.reached(&of(v), &schema);
        assert!(reads(
            json!({ "HUD": { "Scale": 0.6000000238418579, "Flip": true } })
        ));
        assert!(!reads(json!({ "HUD": { "Scale": 0.7, "Flip": true } })));
        assert!(!reads(json!({ "HUD": { "Scale": 0.6, "Flip": false } })));
        assert!(!reads(json!({ "HUD": { "Scale": 0.6 } })));
        // No schema: nothing was checked.
        assert!(!want.reached(&want, &of(Value::Null)));
    }

    #[test]
    fn later_changes_to_the_source_do_not_alter_a_waiting_transfer() {
        let mut s = store();
        s.queue("main", vec![(2, Some("smurf".into()))]);
        s.saved.insert("main".into(), settings("[x]"));
        assert_eq!(s.due("smurf"), Some(settings("[q]")));
    }
}
