//! Riot Client local HTTPS API (endpoint from its lockfile).
//!
//! Confirms sign-in (`GET /rso-auth/v1/authorization` is 200 once signed in),
//! spots a refused one (see [`SignInAttempt`]),
//! starts games (`POST /product-launcher/v1/products/{p}/patchlines/{l}`) and
//! installs them (see [`RiotApi::install_product`]), all language-independent.
//! Only talks to 127.0.0.1; the client's certificate
//! is self-signed, so cert validation is relaxed for this loopback connection
//! only.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};

use crate::http::{self, Tls};
use crate::lol_settings::LolSettings;
use crate::platform::process;

pub struct RiotApi {
    port: u16,
    /// Full `Authorization: ...` header line; empty for unauthenticated APIs.
    auth_header: String,
    tls: Tls,
}

/// Legends of Runeterra's documented local game client API (plain HTTP, no auth).
const RUNETERRA_PORT: u16 = 21337;

/// Riot Client's WAMP event for [`RiotApi::awaits_play`]'s lifecycle phase.
const PHASE_EVENT: &str = "OnJsonApiEvent_riot-client-lifecycle_v1_product-context-phase";

/// Where Riot Client's install dialog puts a game that has no install root yet.
const DEFAULT_INSTALL_ROOT: &str = r"C:\Riot Games";

/// What Riot Client's install dialog installs for `product`/`patchline`, read
/// from the `/rnet-product-registry/v4/products` list the dialog reads: the
/// patchline's `alias` if it names one, into its `root_dir` (backslashes, as
/// the dialog sends it on Windows), else into [`DEFAULT_INSTALL_ROOT`].
fn install_target(
    products: Option<&serde_json::Value>,
    product: &str,
    patchline: &str,
) -> (String, String, String) {
    let line = products
        .and_then(|v| v.as_array())
        .and_then(|all| {
            all.iter()
                .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(product))
        })
        .and_then(|p| p.get("patchlines")?.as_array())
        .and_then(|all| {
            all.iter()
                .find(|l| l.get("id").and_then(|v| v.as_str()) == Some(patchline))
        });
    let text = |v: Option<&serde_json::Value>, key: &str| {
        v.and_then(|v| v.get(key)?.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let alias = line.and_then(|l| l.get("alias"));
    let (product, patchline) = text(alias, "product_id")
        .zip(text(alias, "patchline_id"))
        .unwrap_or_else(|| (product.to_owned(), patchline.to_owned()));
    let root = text(line, "root_dir")
        .map_or_else(|| DEFAULT_INSTALL_ROOT.to_owned(), |r| r.replace('/', "\\"));
    (product, patchline, root)
}

/// Chat presence `private` field: base64 (padding optional) or raw JSON,
/// sometimes a JSON document wrapped in a JSON string.
fn decode_presence_private(private: &str) -> Option<serde_json::Value> {
    use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    let mut value: serde_json::Value = serde_json::from_str(private)
        .ok()
        .or_else(|| serde_json::from_slice(&LENIENT.decode(private.trim()).ok()?).ok())?;
    if let serde_json::Value::String(inner) = &value {
        value = serde_json::from_str(inner).ok()?;
    }
    value.is_object().then_some(value)
}

/// Riot Client's sign-in attempt (`GET /rso-authenticator/v1/authentication`).
/// Its sign-in page answers refused credentials (wrong password, rate limit,
/// ...) by deleting the attempt and starting a new one, which also empties the
/// password box; so an attempt that changed after the credentials were sent
/// means they were refused, however briefly `error` showed.
pub struct SignInAttempt {
    /// `suuid` and `timestamp`, fixed for the attempt's life; `None` between
    /// attempts.
    pub id: Option<String>,
    /// Waiting for a username and password (`type` `auth`), as opposed to a
    /// two-factor code, success, ...
    pub awaiting_credentials: bool,
    /// The service refused the attempt (`error`, e.g. `auth_failure`).
    pub refused: bool,
}

impl SignInAttempt {
    fn of(v: &serde_json::Value) -> Self {
        let text = |key: &str| v.get(key).and_then(|v| v.as_str()).unwrap_or_default();
        let suuid = text("suuid");
        Self {
            id: (!suuid.is_empty()).then(|| format!("{suuid}/{}", text("timestamp"))),
            awaiting_credentials: text("type") == "auth",
            refused: !text("error").is_empty(),
        }
    }

    /// Whether the credentials sent in attempt `sent` (an [`Self::id`]) were
    /// refused. A gap between attempts is not an answer yet.
    pub fn refused_since(&self, sent: &str) -> bool {
        self.refused
            || (self.awaiting_credentials && self.id.as_deref().is_some_and(|id| id != sent))
    }
}

/// How often [`watch_player`] asks Riot Client who is signed in.
const PLAYER_REFRESH: Duration = Duration::from_secs(3);

/// The PUUID of the player signed in to Riot Client, checked every few
/// seconds; `None` while nobody is (Riot Client closed or only in the tray,
/// sign-in form showing). `notify` runs on every change.
pub fn watch_player(notify: impl Fn() + Send + 'static) -> Arc<Mutex<Option<String>>> {
    let shared = Arc::new(Mutex::new(None));
    let out = shared.clone();
    std::thread::spawn(move || {
        loop {
            let next = RiotApi::from_lockfile().and_then(|api| api.player());
            let changed = {
                let mut cur = shared.lock().unwrap_or_else(|e| e.into_inner());
                std::mem::replace(&mut *cur, next.clone()) != next
            };
            if changed {
                notify();
            }
            std::thread::sleep(PLAYER_REFRESH);
        }
    });
    out
}

fn lockfile() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join(r"Riot Games\Riot Client\Config\lockfile"))
}

impl RiotApi {
    pub fn from_lockfile() -> Option<Self> {
        Self::from_lockfile_at(&lockfile()?)
    }

    /// Reads `name:pid:port:password:protocol` from a lockfile. League Client
    /// writes the same format next to its executable.
    pub fn from_lockfile_at(path: &std::path::Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let parts: Vec<&str> = text.trim().split(':').collect();
        if parts.len() < 5 {
            return None;
        }
        let port = parts[2].parse().ok()?;
        let auth_header = format!(
            "Authorization: Basic {}",
            B64.encode(format!("riot:{}", parts[3]))
        );
        Some(Self {
            port,
            auth_header,
            tls: Tls::SelfSigned,
        })
    }

    /// League Client's API, while it runs. Its lockfile sits next to
    /// `LeagueClientUx.exe`.
    pub fn league_client() -> Option<Self> {
        let pid = *process::pids_named(&["LeagueClientUx.exe"]).first()?;
        let exe = process::image_path(pid)?;
        Self::from_lockfile_at(&exe.parent()?.join("lockfile"))
    }

    pub fn runeterra() -> Self {
        Self {
            port: RUNETERRA_PORT,
            auth_header: String::new(),
            tls: Tls::Off,
        }
    }

    /// `None` if the client did not answer.
    fn request(&self, verb: &str, path: &str, body: &[u8]) -> Option<(u32, Vec<u8>)> {
        self.request_within(verb, path, body, 2_000)
    }

    fn request_within(
        &self,
        verb: &str,
        path: &str,
        body: &[u8],
        timeout_ms: u32,
    ) -> Option<(u32, Vec<u8>)> {
        let auth = if self.auth_header.is_empty() {
            String::new()
        } else {
            format!("{}\r\n", self.auth_header)
        };
        http::send(&http::Request {
            host: "127.0.0.1",
            port: self.port,
            tls: self.tls,
            verb,
            path,
            headers: &format!("{auth}Content-Type: application/json\r\n"),
            body,
            timeout_ms,
        })
    }

    /// A message every time Riot Client's lifecycle phase changes, pushed over
    /// its WebSocket (WAMP subscribe, `[5, event]`) instead of asked for.
    /// `None` if the socket can't be opened; the sender hangs up once Riot
    /// Client closes it. A dropped receiver ends the reader with the next event.
    pub fn phase_changes(&self) -> Option<Receiver<()>> {
        let socket = http::WebSocket::connect(&http::Request {
            host: "127.0.0.1",
            port: self.port,
            tls: self.tls,
            verb: "GET",
            path: "/",
            headers: &format!("{}\r\n", self.auth_header),
            body: &[],
            timeout_ms: 2_000,
        })?;
        if !socket.send(&format!("[5,\"{PHASE_EVENT}\"]")) {
            return None;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            while let Some(message) = socket.receive() {
                if message.contains(PHASE_EVENT) && tx.send(()).is_err() {
                    break;
                }
            }
        });
        Some(rx)
    }

    pub fn signed_in(&self) -> bool {
        self.request("GET", "/rso-auth/v1/authorization", &[])
            .is_some_and(|(s, _)| s == 200)
    }

    /// PUUID of the signed-in player (`subject`).
    pub fn player(&self) -> Option<String> {
        let auth = self.get_json("/rso-auth/v1/authorization")?;
        auth.get("subject")?.as_str().map(str::to_owned)
    }

    pub fn sign_in_attempt(&self) -> Option<SignInAttempt> {
        self.get_json("/rso-authenticator/v1/authentication")
            .map(|v| SignInAttempt::of(&v))
    }

    /// The client's own Quit (`POST /process-control/v1/process/quit`, served
    /// by Riot Client and League Client alike; no "games running" dialog).
    /// `false` only if the client refused; one that closes before answering
    /// counts as quitting.
    pub fn quit(&self) -> bool {
        self.request("POST", "/process-control/v1/process/quit", &[])
            .is_none_or(|(s, _)| (200..300).contains(&s))
    }

    pub fn launch_product(&self, product: &str, patchline: &str) -> bool {
        let path = format!("/product-launcher/v1/products/{product}/patchlines/{patchline}");
        self.request("POST", &path, b"{}")
            .is_some_and(|(s, _)| (200..300).contains(&s))
    }

    /// Riot Client signed in, selected `product`/`patchline` and waits for
    /// "Play": its lifecycle reached `WaitForLaunch` for a product context it
    /// won't launch itself (`willAutoLaunch: false`). Riot turns auto-launch
    /// off with a feature flag (`autoLaunch.disabled`), so `--launch-product`
    /// then only selects the game.
    pub fn awaits_play(&self, product: &str, patchline: &str) -> bool {
        let Some(ctx) = self.get_json("/riot-client-lifecycle/v1/product-context") else {
            return false;
        };
        let field = |k: &str| ctx.get(k).and_then(|v| v.as_str());
        field("productId") == Some(product)
            && field("patchlineId") == Some(patchline)
            && ctx.get("willAutoLaunch").and_then(|v| v.as_bool()) == Some(false)
            && self
                .get_json("/riot-client-lifecycle/v1/product-context-phase")
                .is_some_and(|phase| phase == "WaitForLaunch")
    }

    fn get_json(&self, path: &str) -> Option<serde_json::Value> {
        let (status, body) = self.request("GET", path, &[])?;
        if status != 200 {
            return None;
        }
        serde_json::from_slice(&body).ok()
    }

    /// The signed-in player's own presence for `product` (e.g. `valorant`), i.e.
    /// what the game publishes about its current screen for friend lists.
    ///
    /// Newer clients serve it at `/social/v1/presences/multigame`
    /// (`productData`); older ones only in the chat presence list (`private`),
    /// which is the fallback.
    pub fn own_presence(&self, product: &str) -> Option<serde_json::Value> {
        let is_product =
            |p: &&serde_json::Value| p.get("product").and_then(|v| v.as_str()) == Some(product);
        let social = self
            .get_json("/social/v1/presences/multigame")
            .and_then(|all| {
                all.get("presences")?
                    .as_array()?
                    .iter()
                    .filter(is_product)
                    .find_map(|p| match p.get("productData")? {
                        serde_json::Value::String(s) => decode_presence_private(s),
                        v @ serde_json::Value::Object(o) if !o.is_empty() => Some(v.clone()),
                        _ => None,
                    })
            });
        social.or_else(|| {
            let me = self.get_json("/chat/v1/session")?;
            let puuid = me.get("puuid")?.as_str()?;
            let all = self.get_json("/chat/v4/presences")?;
            all.get("presences")?
                .as_array()?
                .iter()
                .filter(|p| p.get("puuid").and_then(|v| v.as_str()) == Some(puuid))
                .filter(is_product)
                .find_map(|p| decode_presence_private(p.get("private")?.as_str()?))
        })
    }

    /// `None`, `Pending`, `Idle` or `Gameplay` (League always reports `None`).
    pub fn session_phase(&self, product: &str) -> Option<String> {
        let sessions = self.get_json("/product-session/v1/external-sessions")?;
        sessions
            .as_object()?
            .values()
            .filter(|s| s.get("productId").and_then(|v| v.as_str()) == Some(product))
            .find_map(|s| s.get("phase")?.as_str().map(str::to_owned))
    }

    /// Legends of Runeterra only: `Menus` or `InProgress`.
    pub fn runeterra_game_state(&self) -> Option<String> {
        let v = self.get_json("/positional-rectangles")?;
        v.get("GameState")?.as_str().map(str::to_owned)
    }

    /// League Client only: `None`, `Lobby`, `Matchmaking`, `ReadyCheck`, `ChampSelect`,
    /// `InProgress`, `EndOfGame`, ...
    pub fn gameflow_phase(&self) -> Option<String> {
        serde_json::from_value(self.get_json("/lol-gameflow/v1/gameflow-phase")?).ok()
    }

    /// League Client only: PUUID of the player signed in to it.
    pub fn league_player(&self) -> Option<String> {
        let summoner = self.get_json("/lol-summoner/v1/current-summoner")?;
        summoner.get("puuid")?.as_str().map(str::to_owned)
    }

    /// League Client only: the signed-in player's settings, `None` until the
    /// client has loaded them.
    pub fn lol_settings(&self) -> Option<LolSettings> {
        if self.get_json("/lol-game-settings/v1/ready")? != true {
            return None;
        }
        Some(LolSettings {
            game: self.get_json("/lol-game-settings/v1/game-settings")?,
            input: self.get_json("/lol-game-settings/v1/input-settings")?,
        })
    }

    /// League Client only: replaces the signed-in player's settings and has the
    /// client store them, on Riot's servers too.
    pub fn apply_lol_settings(&self, settings: &LolSettings) -> bool {
        self.apply_voice_keys(&settings.input);
        let send = |verb: &str, path: &str, body: &[u8]| {
            self.request_within(verb, path, body, 10_000)
                .is_some_and(|(s, _)| (200..300).contains(&s))
        };
        send(
            "PATCH",
            "/lol-game-settings/v1/game-settings",
            settings.game.to_string().as_bytes(),
        ) && send(
            "PATCH",
            "/lol-game-settings/v1/input-settings",
            settings.input.to_string().as_bytes(),
        ) && send("POST", "/lol-game-settings/v1/save", &[])
    }

    /// League Client only: whether the push-to-talk keys in `settings` are the
    /// player's own. While the client starts they can still be blank, along
    /// with what shares a key with them.
    pub fn voice_keys_settled(&self, settings: &LolSettings) -> bool {
        let Some(preferences) = self.get_json(VOICE_PREFERENCES) else {
            return true;
        };
        voice_keys(&settings.input).iter().all(|(k, v)| {
            let own = preferences.get("data").and_then(|d| d.get(k));
            own.is_none_or(|own| own == v)
        })
    }

    /// The push-to-talk keys belong to the party voice preferences: written as
    /// input settings, the client accepts them and puts its own back. Taking
    /// them over also unbinds whatever else uses the same key, so this goes
    /// first and is given time to happen.
    fn apply_voice_keys(&self, input: &serde_json::Value) {
        let keys = voice_keys(input);
        if keys.is_empty() {
            return;
        }
        let current = self.get_json(VOICE_PREFERENCES);
        let current = current.as_ref().and_then(|c| c.get("data"));
        if keys
            .iter()
            .all(|(k, v)| current.and_then(|c| c.get(k)) == Some(v))
        {
            return;
        }
        let body = serde_json::json!({ "schemaVersion": 1, "data": keys }).to_string();
        self.request_within("PATCH", VOICE_PREFERENCES, body.as_bytes(), 10_000);
        std::thread::sleep(std::time::Duration::from_secs(2));
    }

    /// League Client only: whether the signed-in player now has `settings`.
    pub fn has_lol_settings(&self, settings: &LolSettings) -> bool {
        let schema = || {
            Some(LolSettings {
                game: self.get_json("/lol-game-settings/v1/game-settings-schema")?,
                input: self.get_json("/lol-game-settings/v1/input-settings-schema")?,
            })
        };
        self.lol_settings()
            .zip(schema())
            .is_some_and(|(current, schema)| settings.reached(&current, &schema))
    }

    /// e.g. `UpToDate`, `NotInstalled`, `OutOfDate`, `Updating`.
    pub fn patch_state(&self, product: &str, patchline: &str) -> Option<String> {
        let path =
            format!("/patch-proxy/v2/patch-states/products/{product}/patchlines/{patchline}");
        let json = self.get_json(&path)?;
        json.get("state")?.as_str().map(str::to_owned)
    }

    /// Starts installing a game the way Riot Client's own Install button does
    /// (its UI bundle: the install dialog confirms with this request; the
    /// client logs it as `PutPriorityPatchRequestV2 ... (user initiated)`).
    /// No desktop shortcut, unlike the dialog's default: nobody ticked it.
    /// The client may install dependencies (DirectX, ...) before answering,
    /// hence the long timeout.
    pub fn install_product(&self, product: &str, patchline: &str) -> bool {
        self.priority_patch(
            product,
            patchline,
            |root| serde_json::json!({ "createShortcut": false, "installPath": root }),
        )
    }

    /// Starts an update the way Riot Client's Update button does (shown for
    /// `OutOfDate`, `Paused` and `NeedsRepair`): the same request with an
    /// empty body.
    pub fn update_product(&self, product: &str, patchline: &str) -> bool {
        self.priority_patch(product, patchline, |_| serde_json::json!({}))
    }

    /// `PUT /patch-proxy/v2/priority-patch/...` for the patchline Riot
    /// Client's buttons patch (see [`install_target`]); `body` gets the
    /// install root.
    fn priority_patch(
        &self,
        product: &str,
        patchline: &str,
        body: impl FnOnce(String) -> serde_json::Value,
    ) -> bool {
        let products = self.get_json("/rnet-product-registry/v4/products");
        let (product, patchline, root) = install_target(products.as_ref(), product, patchline);
        let path =
            format!("/patch-proxy/v2/priority-patch/products/{product}/patchlines/{patchline}");
        self.request_within("PUT", &path, body(root).to_string().as_bytes(), 60_000)
            .is_some_and(|(s, _)| (200..300).contains(&s))
    }

    /// `productId` of every product Riot Client is downloading or installing
    /// right now (empty string for an entry without one); empty when idle.
    pub fn active_updates(&self) -> Option<Vec<String>> {
        let list = self.get_json("/patch-proxy/v1/active-updates")?;
        Some(
            list.as_array()?
                .iter()
                .map(|k| {
                    let id = k.get("productId").and_then(|v| v.as_str());
                    id.unwrap_or_default().to_owned()
                })
                .collect(),
        )
    }
}

const VOICE_PREFERENCES: &str = "/lol-settings/v2/account/LCUPreferences/lol-premade-voice";

/// The push-to-talk keys of input settings, as the voice preferences have them.
fn voice_keys(input: &serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    let mut keys = serde_json::Map::new();
    for (event, preference) in [
        ("evtPushToTalk", "pushToTalkKey"),
        ("evtPushToTalkTeam", "pushToTalkTeamKey"),
    ] {
        if let Some(key) = input.get("GameEvents").and_then(|e| e.get(event)) {
            let key = if key.is_null() {
                "[<Unbound>]".into()
            } else {
                key.clone()
            };
            keys.insert(preference.into(), key);
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn refused_when_the_attempt_errs_or_restarts() {
        let attempt = |kind: &str, error: &str, suuid: &str| {
            SignInAttempt::of(
                &json!({ "type": kind, "error": error, "suuid": suuid, "timestamp": "1" }),
            )
        };
        let sent = "a/1";
        // Still checking the credentials, or asking for a two-factor code.
        assert!(!attempt("auth", "", "a").refused_since(sent));
        assert!(!attempt("multifactor", "", "a").refused_since(sent));
        // Refused, then dropped and started again by the sign-in page.
        assert!(attempt("auth", "auth_failure", "a").refused_since(sent));
        assert!(!attempt("", "", "").refused_since(sent));
        assert!(attempt("auth", "", "b").refused_since(sent));
    }

    /// Answers each request with the next status; returns the request heads
    /// and bodies it saw.
    fn serve(statuses: Vec<u16>) -> (RiotApi, std::thread::JoinHandle<Vec<(String, String)>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let api = RiotApi {
            port: listener.local_addr().unwrap().port(),
            auth_header: String::new(),
            tls: Tls::Off,
        };
        let seen = std::thread::spawn(move || {
            statuses
                .into_iter()
                .map(|status| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut head = String::new();
                    reader.read_line(&mut head).unwrap();
                    let mut length = 0;
                    loop {
                        let mut line = String::new();
                        reader.read_line(&mut line).unwrap();
                        if line.trim().is_empty() {
                            break;
                        }
                        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                            length = n.trim().parse().unwrap();
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    write!(
                        stream,
                        "HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                    let head = head.trim_end_matches(" HTTP/1.1\r\n").to_owned();
                    (head, String::from_utf8(body).unwrap())
                })
                .collect()
        });
        (api, seen)
    }

    #[test]
    fn lol_settings_are_written_then_saved() {
        let settings = LolSettings {
            game: json!({ "HUD": { "MinimapScale": 1.5 } }),
            input: json!({ "GameEvents": { "evtCastSpell1": "[q]" } }),
        };
        let (api, seen) = serve(vec![200, 200, 204]);
        assert!(api.apply_lol_settings(&settings));
        assert_eq!(
            seen.join().unwrap(),
            [
                (
                    "PATCH /lol-game-settings/v1/game-settings".into(),
                    settings.game.to_string()
                ),
                (
                    "PATCH /lol-game-settings/v1/input-settings".into(),
                    settings.input.to_string()
                ),
                ("POST /lol-game-settings/v1/save".into(), String::new()),
            ]
        );
        // A refused write must not count as done.
        let (api, seen) = serve(vec![200, 500]);
        assert!(!api.apply_lol_settings(&settings));
        assert_eq!(seen.join().unwrap().len(), 2);
    }

    #[test]
    fn push_to_talk_keys_go_to_voice_before_the_settings() {
        let settings = LolSettings {
            game: json!({}),
            input: json!({ "GameEvents": { "evtPushToTalk": null, "evtPushToTalkTeam": "[c]" } }),
        };
        let (api, seen) = serve(vec![404, 204, 200, 200, 204]);
        assert!(api.apply_lol_settings(&settings));
        let seen = seen.join().unwrap();
        let voice = "/lol-settings/v2/account/LCUPreferences/lol-premade-voice";
        assert_eq!(seen[0].0, format!("GET {voice}"));
        assert_eq!(seen[1].0, format!("PATCH {voice}"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&seen[1].1).unwrap()["data"],
            json!({ "pushToTalkKey": "[<Unbound>]", "pushToTalkTeamKey": "[c]" })
        );
        assert_eq!(seen[3].0, "PATCH /lol-game-settings/v1/input-settings");
    }

    #[test]
    fn install_follows_the_patchline_alias_and_root() {
        let products = json!([
            { "id": "valorant", "patchlines": [
                { "id": "pbe", "root_dir": "D:/Elsewhere" },
                { "id": "live", "root_dir": "D:/Games/Riot" },
            ]},
            { "id": "teamfighttactics", "patchlines": [
                { "id": "live", "root_dir": "", "alias": {
                    "product_id": "league_of_legends", "patchline_id": "live" } },
            ]},
        ]);
        assert_eq!(
            install_target(Some(&products), "valorant", "live"),
            ("valorant".into(), "live".into(), r"D:\Games\Riot".into())
        );
        assert_eq!(
            install_target(Some(&products), "teamfighttactics", "live"),
            (
                "league_of_legends".into(),
                "live".into(),
                DEFAULT_INSTALL_ROOT.into()
            )
        );
        assert_eq!(
            install_target(None, "bacon", "live"),
            ("bacon".into(), "live".into(), DEFAULT_INSTALL_ROOT.into())
        );
    }
}
