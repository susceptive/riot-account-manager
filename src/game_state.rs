//! Is the player queued, in champion/agent select or in a match?
//!
//! Switching restarts Riot Client, which abandons any of those and earns a
//! leaver/dodge penalty, so switching is blocked while one is detected.
//! Sources per game (the same ones companion apps read):
//!
//! - League (and TFT inside its client): League Client API gameflow phase,
//!   else the presence League publishes.
//! - VALORANT: own presence (`sessionLoopState` / `partyState`).
//! - TFT standalone: `%LOCALAPPDATA%\TFT\Saved\Logs\TFT.log` (teambuilder
//!   phase, lobby state, Idle -> Gameplay session changes).
//! - Legends of Runeterra: its documented local game client API.
//! - Any game: Riot Client's product session phase; `Gameplay` means a match.
//! - Riot Client updating a game (or itself): closing it would cut the update off.
//!
//! A game that is open but reports nothing readable counts as busy.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use crate::availability;
use crate::games::{GAMES, Game};
use crate::platform::process::{self, ProcessInfo};
use crate::platform::window;
use crate::riot_api::RiotApi;

const REFRESH: Duration = Duration::from_secs(2);
const LEAGUE: &str = "League of Legends";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Busy {
    /// Searching for a match or accepting one.
    Queue(&'static str),
    /// Champion/agent select.
    Select(&'static str),
    InGame(&'static str),
    /// Game is open but doesn't say which screen it's on.
    GameOpen(&'static str),
    /// Riot Client is downloading or installing an update.
    Updating(&'static str),
}

impl Busy {
    pub fn game(self) -> &'static str {
        match self {
            Self::Queue(g)
            | Self::Select(g)
            | Self::InGame(g)
            | Self::GameOpen(g)
            | Self::Updating(g) => g,
        }
    }

    /// Locale key of the explanation; takes `{game}`.
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Queue(_) => "busy_queue",
            Self::Select(_) => "busy_select",
            Self::InGame(_) => "busy_in_game",
            Self::GameOpen(_) => "busy_game_open",
            Self::Updating(_) => "busy_updating",
        }
    }
}

fn running<'a>(procs: &'a [ProcessInfo], name: &str) -> Option<&'a ProcessInfo> {
    procs.iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

/// League Client's lockfile sits next to `LeagueClientUx.exe`.
fn league_phase(ux: &ProcessInfo) -> Option<String> {
    let dir = process::image_path(ux.pid)?.parent()?.to_path_buf();
    RiotApi::from_lockfile_at(&dir.join("lockfile"))?.gameflow_phase()
}

/// League Client gameflow phase -> busy state. Lobby, idle and post-game
/// screens are safe.
fn league_busy(phase: &str) -> Option<Busy> {
    match phase {
        "Matchmaking" | "CheckedIntoTournament" | "ReadyCheck" => Some(Busy::Queue(LEAGUE)),
        "ChampSelect" => Some(Busy::Select(LEAGUE)),
        "GameStart" | "InProgress" | "Reconnect" | "WaitingForStats" | "PreEndOfGame" => {
            Some(Busy::InGame(LEAGUE))
        }
        _ => None,
    }
}

/// A field that has lived both at the top level and inside a nested block.
fn field<'a>(private: &'a Value, block: &str, key: &str) -> Option<&'a str> {
    private
        .get(block)
        .and_then(|b| b.get(key))
        .or_else(|| private.get(key))
        .and_then(Value::as_str)
}

/// What a game says about the screen it is on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    /// Menus, lobby, practice range: switching is fine.
    Safe,
    Busy(Busy),
}

/// `None` if the presence document has a layout we don't know.
fn presence_screen(game: &'static str, private: &Value) -> Option<Screen> {
    use Screen::Safe;
    let busy = Screen::Busy;
    // VALORANT style: session loop + party state.
    if let Some(session) = field(private, "matchPresenceData", "sessionLoopState") {
        let party = field(private, "partyPresenceData", "partyState").unwrap_or("DEFAULT");
        let flow = field(private, "matchPresenceData", "provisioningFlow").unwrap_or("");
        let map = field(private, "matchPresenceData", "matchMap").unwrap_or("");
        let on_range = flow == "ShootingRange"
            || map
                .rsplit('/')
                .next()
                .is_some_and(|m| m == "Range" || m.starts_with("RangeV"));
        return Some(match session {
            "INGAME" | "PREGAME" if on_range => Safe,
            "INGAME" => busy(Busy::InGame(game)),
            "PREGAME" => busy(Busy::Select(game)),
            "MENUS" => match party {
                "DEFAULT" | "CUSTOM_GAME_SETUP" => Safe,
                "MATCHMAKING"
                | "STARTING_MATCHMAKING"
                | "LEAVING_MATCHMAKING"
                | "MATCHMADE_GAME_STARTING"
                | "CUSTOM_GAME_STARTING" => busy(Busy::Queue(game)),
                _ => busy(Busy::GameOpen(game)),
            },
            _ => busy(Busy::GameOpen(game)),
        });
    }
    // League style: one game status word.
    let status = private.get("gameStatus")?.as_str()?;
    Some(match status {
        "outOfGame" | "" => Safe,
        s if s.starts_with("hosting_") => Safe,
        "inQueue" => busy(Busy::Queue(game)),
        "championSelect" => busy(Busy::Select(game)),
        "inGame" => busy(Busy::InGame(game)),
        _ => busy(Busy::GameOpen(game)),
    })
}

const TFT: &str = "Teamfight Tactics";
/// Catch-up read size; `TFT.log` grows to tens of MB per session.
const TFT_LOG_CHUNK: usize = 4 * 1024 * 1024;

/// Where reading `TFT.log` left off, so each check only reads what was
/// appended. A new log file (new client session) starts over.
#[derive(Default)]
struct TftLog {
    created: Option<std::time::SystemTime>,
    offset: u64,
    screen: Option<Screen>,
}

fn tft_log_screen() -> Option<Screen> {
    use std::io::{Read, Seek, SeekFrom};
    static LOG: Mutex<TftLog> = Mutex::new(TftLog {
        created: None,
        offset: 0,
        screen: None,
    });
    let local = std::env::var_os("LOCALAPPDATA")?;
    let path = std::path::PathBuf::from(local).join(r"TFT\Saved\Logs\TFT.log");
    let mut file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let mut log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    let created = meta.created().ok();
    if log.created != created || meta.len() < log.offset {
        *log = TftLog {
            created,
            ..TftLog::default()
        };
    }
    file.seek(SeekFrom::Start(log.offset)).ok()?;
    let mut chunk =
        Vec::with_capacity(TFT_LOG_CHUNK.min(meta.len().saturating_sub(log.offset) as usize));
    loop {
        chunk.clear();
        (&mut file)
            .take(TFT_LOG_CHUNK as u64)
            .read_to_end(&mut chunk)
            .ok()?;
        // Only whole lines; a partial last line is read again next time.
        let Some(end) = chunk.iter().rposition(|&b| b == b'\n').map(|i| i + 1) else {
            break;
        };
        if let Some(screen) = tft_log_marker(&String::from_utf8_lossy(&chunk[..end])) {
            log.screen = Some(screen);
        }
        log.offset += end as u64;
        if chunk.len() < TFT_LOG_CHUNK {
            break;
        }
        file.seek(SeekFrom::Start(log.offset)).ok()?;
    }
    log.screen
}

/// Screen from the most recent marker in `log`, `None` if there is none.
/// Lobby states count only when entered (the log also prints
/// `Exiting LobbyState[...]`).
fn tft_log_marker(log: &str) -> Option<Screen> {
    use Screen::Safe;
    const QUEUE: Screen = Screen::Busy(Busy::Queue(TFT));
    const IN_GAME: Screen = Screen::Busy(Busy::InGame(TFT));
    const MARKERS: [(&str, Screen); 12] = [
        ("Entering LobbyState[ETFTLobbyState::Frontend]", Safe),
        ("Entering LobbyState[ETFTLobbyState::SoloMode]", Safe),
        ("Entering LobbyState[ETFTLobbyState::SocialMode]", Safe),
        (
            "Entering LobbyState[ETFTLobbyState::EndOfGameSummary]",
            Safe,
        ),
        ("Entering LobbyState[ETFTLobbyState::Matchmaking]", QUEUE),
        ("Entering LobbyState[ETFTLobbyState::InGame]", IN_GAME),
        (r#""phaseName":"MATCHMAKING""#, QUEUE),
        (r#""phaseName":"AFK_CHECK""#, QUEUE),
        (r#""phaseName":"CHAMPION_SELECT""#, IN_GAME),
        ("teambuilder/v1/removedFromServiceV1", Safe),
        ("updated phase from Idle to Gameplay", IN_GAME),
        ("updated phase from Gameplay to", Safe),
    ];
    MARKERS
        .iter()
        .filter_map(|(needle, screen)| log.rfind(needle).map(|pos| (pos, *screen)))
        .max_by_key(|(pos, _)| *pos)
        .map(|(_, screen)| screen)
}

/// `C:\a/B` and `c:/a\b` compare equal.
fn normalized(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

fn pids_named(procs: &[ProcessInfo], names: &[&str]) -> Vec<u32> {
    procs
        .iter()
        .filter(|p| names.iter().any(|n| p.name.eq_ignore_ascii_case(n)))
        .map(|p| p.pid)
        .collect()
}

/// The game itself, not just its launcher, with a window on screen.
fn game_open(game: &Game, procs: &[ProcessInfo]) -> bool {
    let mut pids = pids_named(procs, game.game_processes);
    // Renamed or unlisted executable: any Unreal game binary started from the
    // game's install folder.
    if let Some(dir) = availability::install_dir(game) {
        let dir = normalized(&dir) + "\\";
        pids.extend(
            procs
                .iter()
                .filter(|p| p.name.to_ascii_lowercase().ends_with("-win64-shipping.exe"))
                .filter(|p| {
                    process::image_path(p.pid)
                        .is_some_and(|path| normalized(&path).starts_with(&dir))
                })
                .map(|p| p.pid),
        );
    }
    !pids.is_empty() && window::has_window(&pids)
}

/// Non-League games; `None` when it is safe to switch.
fn open_game_state(game: &'static Game) -> Option<Busy> {
    let api = RiotApi::from_lockfile();
    // Games report `Gameplay` to Riot Client for the length of a match.
    if api
        .as_ref()
        .and_then(|a| a.session_phase(game.product))
        .as_deref()
        == Some("Gameplay")
    {
        return Some(Busy::InGame(game.name));
    }
    let presence = || {
        api.as_ref()
            .and_then(|a| a.own_presence(game.product))
            .and_then(|private| presence_screen(game.name, &private))
    };
    let screen = match game.product {
        "bacon" => RiotApi::runeterra().runeterra_game_state().map(|state| {
            if state == "InProgress" {
                Screen::Busy(Busy::InGame(game.name))
            } else {
                Screen::Safe
            }
        }),
        "teamfighttactics" => tft_log_screen().or_else(presence),
        _ => presence(),
    };
    match screen {
        Some(Screen::Safe) => None,
        Some(Screen::Busy(b)) => Some(b),
        // Nothing readable: treat the whole game as busy rather than risk a penalty.
        None => Some(Busy::GameOpen(game.name)),
    }
}

/// The game Riot Client is patching, or Riot Client itself when the update
/// isn't one of ours.
fn updating() -> Option<Busy> {
    let products = RiotApi::from_lockfile()?.active_updates()?;
    if products.is_empty() {
        return None;
    }
    let game = products
        .iter()
        .find_map(|p| GAMES.iter().find(|g| g.product == p))
        .map_or("Riot Client", |g| g.name);
    Some(Busy::Updating(game))
}

/// `None` when switching accounts is safe.
pub fn detect() -> Option<Busy> {
    let procs = process::list();
    let game_running = window::has_window(&pids_named(&procs, &["League of Legends.exe"]));
    let client = running(&procs, "LeagueClientUx.exe");
    // The client's phase wins: League of Legends.exe can linger for minutes
    // after the match while the client is already back in the lobby.
    let busy = match client.and_then(league_phase) {
        Some(phase) => league_busy(&phase),
        None if game_running => Some(Busy::InGame(LEAGUE)),
        // Client up but its API silent: use League's presence, and if that is
        // unreadable too, stay blocked rather than guess.
        None if client.is_some() => match RiotApi::from_lockfile()
            .and_then(|api| api.own_presence("league_of_legends"))
            .and_then(|p| presence_screen(LEAGUE, &p))
        {
            Some(Screen::Safe) => None,
            Some(Screen::Busy(b)) => Some(b),
            None => Some(Busy::GameOpen(LEAGUE)),
        },
        None => None,
    };
    if busy.is_some() {
        return busy;
    }
    GAMES
        .iter()
        .filter(|g| g.name != LEAGUE && game_open(g, &procs))
        .find_map(open_game_state)
        .or_else(updating)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// First check not finished yet (right after the app starts).
    Checking,
    Free,
    Busy(Busy),
}

/// Checks immediately, then every couple of seconds, so a queue or match
/// already running at startup is caught too. `notify` runs on every change.
pub fn watch(notify: impl Fn() + Send + 'static) -> Arc<Mutex<State>> {
    let shared = Arc::new(Mutex::new(State::Checking));
    let out = shared.clone();
    std::thread::spawn(move || {
        loop {
            let next = detect().map_or(State::Free, State::Busy);
            let changed = {
                let mut cur = shared.lock().unwrap_or_else(|e| e.into_inner());
                std::mem::replace(&mut *cur, next) != next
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
    use serde_json::json;

    use super::{Busy, LEAGUE, Screen, league_busy, presence_screen};

    #[test]
    fn league_phases_block_queue_select_and_match_only() {
        for phase in ["Matchmaking", "ReadyCheck", "CheckedIntoTournament"] {
            assert_eq!(league_busy(phase), Some(Busy::Queue(LEAGUE)), "{phase}");
        }
        assert_eq!(league_busy("ChampSelect"), Some(Busy::Select(LEAGUE)));
        for phase in [
            "GameStart",
            "InProgress",
            "Reconnect",
            "WaitingForStats",
            "PreEndOfGame",
        ] {
            assert_eq!(league_busy(phase), Some(Busy::InGame(LEAGUE)), "{phase}");
        }
        for phase in ["None", "Lobby", "EndOfGame"] {
            assert_eq!(league_busy(phase), None, "{phase}");
        }
    }

    #[test]
    fn valorant_presence_maps_queue_select_match_and_range() {
        const V: &str = "VALORANT";
        let p = |session: &str, party: &str, map: &str| {
            json!({
                "matchPresenceData": {"sessionLoopState": session, "matchMap": map},
                "partyPresenceData": {"partyState": party}
            })
        };
        let at = |session, party, map| presence_screen(V, &p(session, party, map));
        assert_eq!(at("MENUS", "DEFAULT", ""), Some(Screen::Safe));
        assert_eq!(
            at("MENUS", "MATCHMAKING", ""),
            Some(Screen::Busy(Busy::Queue(V)))
        );
        assert_eq!(
            at("MENUS", "MATCHMADE_GAME_STARTING", ""),
            Some(Screen::Busy(Busy::Queue(V)))
        );
        assert_eq!(
            at("PREGAME", "DEFAULT", "/Game/Maps/Ascent/Ascent"),
            Some(Screen::Busy(Busy::Select(V)))
        );
        assert_eq!(
            at("INGAME", "DEFAULT", "/Game/Maps/Ascent/Ascent"),
            Some(Screen::Busy(Busy::InGame(V)))
        );
        assert_eq!(
            at("INGAME", "DEFAULT", "/Game/Maps/Poveglia/RangeV2"),
            Some(Screen::Safe)
        );
        assert_eq!(at("MENUS", "CUSTOM_GAME_SETUP", ""), Some(Screen::Safe));
        assert_eq!(
            at("MENUS", "CUSTOM_GAME_STARTING", ""),
            Some(Screen::Busy(Busy::Queue(V)))
        );
        // Unknown party or loop state: stay blocked.
        assert_eq!(
            at("MENUS", "SOMETHING_NEW", ""),
            Some(Screen::Busy(Busy::GameOpen(V)))
        );
        assert_eq!(
            at("REPLAY", "DEFAULT", ""),
            Some(Screen::Busy(Busy::GameOpen(V)))
        );
        let range = json!({
            "matchPresenceData": {"sessionLoopState": "INGAME", "provisioningFlow": "ShootingRange"}
        });
        assert_eq!(presence_screen(V, &range), Some(Screen::Safe));
        // Older flat layout.
        let flat = json!({"sessionLoopState": "INGAME", "partyState": "DEFAULT"});
        assert_eq!(
            presence_screen(V, &flat),
            Some(Screen::Busy(Busy::InGame(V)))
        );
    }

    #[test]
    fn tft_log_uses_the_latest_marker() {
        use super::{TFT, tft_log_marker};
        let lobby = "TFTLobbySubsystem: Entering LobbyState[ETFTLobbyState::SoloMode]\n";
        let queue = "RGIOPRms: 'teambuilder/v1/tbdGameDtoV1/tft' payload '{\"counter\":0,\"phaseName\":\"MATCHMAKING\",\"queueId\":1100}'\n";
        let left = "RGIOPRms: 'teambuilder/v1/removedFromServiceV1'\n";
        let play = "product-session: Session for teamfighttactics.live updated phase from Idle to Gameplay\n";
        let over = "product-session: Session for teamfighttactics.live updated phase from Gameplay to Idle\n";
        let summary = "TFTLobbySubsystem: Entering LobbyState[ETFTLobbyState::EndOfGameSummary]\n";
        assert_eq!(tft_log_marker("nothing relevant\n"), None);
        assert_eq!(tft_log_marker(lobby), Some(Screen::Safe));
        // Leaving a lobby state is not entering it: still queued.
        let exit_social = "TFTLobbySubsystem: Exiting LobbyState[ETFTLobbyState::SocialMode]\n";
        assert_eq!(
            tft_log_marker(&[lobby, queue, exit_social].concat()),
            Some(Screen::Busy(Busy::Queue(TFT)))
        );
        assert_eq!(
            tft_log_marker(&[lobby, queue].concat()),
            Some(Screen::Busy(Busy::Queue(TFT)))
        );
        assert_eq!(
            tft_log_marker(&[lobby, queue, left].concat()),
            Some(Screen::Safe)
        );
        assert_eq!(
            tft_log_marker(&[lobby, queue, play].concat()),
            Some(Screen::Busy(Busy::InGame(TFT)))
        );
        assert_eq!(
            tft_log_marker(&[queue, play, over, summary].concat()),
            Some(Screen::Safe)
        );
    }

    #[test]
    fn league_style_presence_and_unknown_formats() {
        const T: &str = "Teamfight Tactics";
        let s = |status: &str| presence_screen(T, &json!({ "gameStatus": status }));
        assert_eq!(s("outOfGame"), Some(Screen::Safe));
        assert_eq!(s("hosting_RANKED_TFT"), Some(Screen::Safe));
        assert_eq!(s("inQueue"), Some(Screen::Busy(Busy::Queue(T))));
        assert_eq!(s("championSelect"), Some(Screen::Busy(Busy::Select(T))));
        assert_eq!(s("inGame"), Some(Screen::Busy(Busy::InGame(T))));
        assert_eq!(s("somethingNew"), Some(Screen::Busy(Busy::GameOpen(T))));
        assert_eq!(presence_screen(T, &json!({ "unrelated": 1 })), None);
    }
}
