//! Account switch, sign-in and game launch, run on a worker thread.
//!
//! 1. Refuse if queued, in select or in a match (see [`crate::game_state`]).
//! 2. Close Riot Client and game lobbies (through their own Quit first, see
//!    [`quit_gracefully`]), drop the remembered Riot session.
//! 3. Start Riot Client with `--launch-product`.
//! 4. Find the sign-in form via UI Automation and type the credentials.
//! 5. Confirm sign-in through the client's local API; credentials it refused
//!    (a stray key press while typing, ...) end the run right away.
//! 6. Start the game through the same API unless it is already starting; if
//!    Riot Client is updating it, wait for the update and start it then. An
//!    update nobody started is started through the same API, and a game that
//!    is not installed is installed through it (after the user agreed); both
//!    are then waited out the same way.
//!
//! Riot Client closed by the user, at any point after its window showed and
//! before the game starts, ends the run too (see [`CloseWatch`]).
//!
//! Keys are only sent while the Riot Client window is in the foreground; if
//! focus moves elsewhere, sign-in aborts so the password can't land in another
//! window.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use zeroize::Zeroizing;

use crate::availability::{self, Availability};
use crate::game_state::{self, Busy};
use crate::games::{GAMES, Game};
use crate::platform::uia::{Automation, ComGuard, LoginFields, focus};
use crate::platform::{elevation, input, process, window};
use crate::riot_api::RiotApi;

const RIOT_CLIENT_PROCESSES: &[&str] = &[
    "RiotClientServices.exe",
    "Riot Client.exe",
    "RiotClientUx.exe",
    "RiotClientUxRender.exe",
    "RiotClientCrashHandler.exe",
];
/// Own the sign-in window (current Electron UX and legacy CEF UX).
const RIOT_UX_PROCESSES: &[&str] = &["Riot Client.exe", "RiotClientUx.exe"];
const DEFAULT_CLIENT: &str = r"C:\Riot Games\Riot Client\RiotClientServices.exe";

const WINDOW_TIMEOUT: Duration = Duration::from_secs(90);
const FORM_TIMEOUT: Duration = Duration::from_secs(45);
/// Enough to type a two-factor code.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(180);
/// Password box still visible this long after submit = credentials rejected,
/// for a client whose API doesn't say so (see [`RiotApi::sign_in_attempt`]).
const WRONG_PASSWORD_AFTER: Duration = Duration::from_secs(20);
/// Wait this long for the sign-in page to start its attempt before typing.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(5);
/// No Riot Client window for this long = the user closed it. Covers the
/// window being recreated while the client boots.
const CLOSED_AFTER: Duration = Duration::from_secs(4);
/// How long League Client and Riot Client each get to close through their own Quit.
const QUIT_TIMEOUT: Duration = Duration::from_secs(10);
/// Lets `--launch-product` start the game on its own after sign-in, unless
/// Riot Client says it won't (see [`RiotApi::awaits_play`]).
const AUTO_LAUNCH_GRACE: Duration = Duration::from_secs(6);
/// Keep asking the client to launch while it finishes loading.
const LAUNCH_API_TIMEOUT: Duration = Duration::from_secs(45);
/// Wait this long for a transient patch state (`CheckingForUpdate`, ...) to
/// settle before pressing "Play" without knowing it.
const PATCH_SETTLE: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(400);
/// Patch state polling while Riot Client updates the game.
const UPDATE_POLL: Duration = Duration::from_secs(2);
/// Sign-in restarts this many times if another window takes the foreground.
const FOCUS_ATTEMPTS: u32 = 5;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Step {
    Close,
    Open,
    Wait,
    SignIn,
    Game,
}

impl Step {
    pub const ALL: [Step; 5] = [
        Step::Close,
        Step::Open,
        Step::Wait,
        Step::SignIn,
        Step::Game,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Step::Close => "step_close",
            Step::Open => "step_open",
            Step::Wait => "step_wait",
            Step::SignIn => "step_sign_in",
            Step::Game => "step_game",
        }
    }
}

#[derive(Debug)]
pub enum LaunchError {
    ClientNotFound,
    /// Queued, in select or in a match; switching now earns a penalty.
    Busy(Busy),
    WindowTimeout,
    FocusLost,
    LoginFailed,
    /// Riot Client was closed before sign-in finished.
    ClientClosed,
    /// Riot Client runs as administrator, so this app must be elevated too.
    NeedsAdmin,
    /// Signed in, but the client never accepted the launch request.
    GameLaunchFailed,
    /// A newer launch started while this one waited for a game update; its
    /// dialog is gone, so this is never shown.
    Superseded,
    /// The user declined to install the game; their dialog is gone.
    InstallDeclined,
    Other(String),
}

pub enum Event {
    Step(Step),
    /// Signed in as the player with this PUUID.
    SignedIn(String),
    /// Signed in; Riot Client is updating the game, which starts once the
    /// update finishes. The run goes on without the dialog if it is closed.
    Updating,
    /// Signed in, but the game is not installed and the user was not asked
    /// before the launch. The run waits for the answer: `true` installs it.
    InstallNeeded(Sender<bool>),
    /// Riot Client is installing the game, which starts once it is installed;
    /// like [`Event::Updating`] otherwise.
    Installing,
    /// Riot Client refused the install request: the user has to press Install
    /// there. The run waits for that install like for [`Event::Installing`],
    /// which follows once it shows up.
    InstallManual,
    /// Riot Client refused the update request: the user has to press Update
    /// there. [`Event::Updating`] follows once the update shows up.
    UpdateManual,
    Done,
    Failed(LaunchError),
}

pub struct Request {
    pub client: PathBuf,
    pub username: Zeroizing<String>,
    pub password: Zeroizing<String>,
    pub game: &'static Game,
    /// The user already agreed to install the game if it is not installed.
    pub install: bool,
}

/// First existing of: the paths Riot's installer recorded, a `Riot Client`
/// folder above an installed game, the default install path. Records outlive
/// the files (uninstalling a game can take Riot Client with it while
/// `RiotClientInstalls.json` still points there).
pub fn detect_client() -> Option<PathBuf> {
    let recorded = std::fs::read(crate::paths::riot_program_data().join("RiotClientInstalls.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .map(|v| recorded_clients(&v))
        .unwrap_or_default();
    let beside_games = GAMES
        .iter()
        .filter_map(availability::install_dir)
        .flat_map(|dir| {
            dir.ancestors()
                .skip(1)
                .map(|d| d.join(r"Riot Client\RiotClientServices.exe"))
                .collect::<Vec<_>>()
        });
    recorded
        .into_iter()
        .chain(beside_games)
        .chain([PathBuf::from(DEFAULT_CLIENT)])
        .find(|p| p.is_file())
}

/// Client paths in `RiotClientInstalls.json`, preferred ones first.
fn recorded_clients(installs: &serde_json::Value) -> Vec<PathBuf> {
    let named = ["rc_default", "rc_live", "rc_beta"]
        .iter()
        .filter_map(|k| installs.get(k));
    let mapped = ["patchlines", "associated_client"]
        .iter()
        .filter_map(|k| installs.get(k)?.as_object())
        .flat_map(|m| m.values());
    named
        .chain(mapped)
        .filter_map(|v| v.as_str().map(PathBuf::from))
        .collect()
}

pub fn resolve_client(override_path: Option<&str>) -> Option<PathBuf> {
    match override_path {
        Some(p) if Path::new(p).is_file() => Some(PathBuf::from(p)),
        _ => detect_client(),
    }
}

/// Bumped by every [`spawn`]: a run still waiting for a game update stops
/// instead of pressing "Play" over a newer one.
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn spawn(req: Request, notify: impl Fn() + Send + 'static) -> Receiver<Event> {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let progress = Progress {
            tx,
            notify: &notify,
        };
        let result = run(&req, &progress, generation);
        progress.send(match result {
            Ok(()) => Event::Done,
            Err(e) => Event::Failed(e),
        });
    });
    rx
}

struct Progress<'a> {
    tx: Sender<Event>,
    notify: &'a dyn Fn(),
}

impl Progress<'_> {
    fn send(&self, e: Event) {
        let _ = self.tx.send(e);
        (self.notify)();
    }
    fn step(&self, s: Step) {
        self.send(Event::Step(s));
    }
}

fn wait_until<T>(timeout: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + timeout;
    loop {
        if let Some(v) = f() {
            return Some(v);
        }
        if Instant::now() >= end {
            return None;
        }
        std::thread::sleep(POLL);
    }
}

fn riot_window() -> Option<HWND> {
    window::main_window_of(&process::pids_named(RIOT_UX_PROCESSES))
}

/// Any Riot Client window, minimized included. Closing it leaves Riot Client
/// in the tray without one.
fn riot_open() -> bool {
    window::has_window(&process::pids_named(RIOT_UX_PROCESSES))
}

/// Notices the user closing Riot Client: no window of it for `CLOSED_AFTER`.
struct CloseWatch {
    seen: Instant,
}

impl CloseWatch {
    fn new() -> Self {
        Self {
            seen: Instant::now(),
        }
    }

    fn check(&mut self) -> Result<(), LaunchError> {
        if riot_open() {
            self.seen = Instant::now();
        } else if self.seen.elapsed() >= CLOSED_AFTER {
            return Err(LaunchError::ClientClosed);
        }
        Ok(())
    }
}

fn start_client(req: &Request) -> Result<(), LaunchError> {
    Command::new(&req.client)
        .arg(format!("--launch-product={}", req.game.product))
        .arg(format!("--launch-patchline={}", req.game.patchline))
        .spawn()
        .map(drop)
        .map_err(|e| match e.raw_os_error() {
            Some(740) => LaunchError::NeedsAdmin, // ERROR_ELEVATION_REQUIRED
            _ => LaunchError::Other(e.to_string()),
        })
}

/// Closes League Client, then Riot Client, through their own Quit so they end
/// their Vanguard session. Killed instead, Vanguard's service (`vgc`) outlives
/// them and the next Riot Client start can wait ~40 s for it to restart.
/// Whatever is still running afterwards is left to the caller to kill.
fn quit_gracefully() {
    // League Client first: it runs on top of Riot Client.
    if let Some(league) = GAMES.iter().find(|g| g.product == "league_of_legends") {
        // Its lockfile sits next to `LeagueClientUx.exe`.
        let api = process::pids_named(&["LeagueClientUx.exe"])
            .first()
            .and_then(|&pid| process::image_path(pid))
            .and_then(|exe| RiotApi::from_lockfile_at(&exe.parent()?.join("lockfile")));
        quit_and_wait(api, league.client_processes);
    }
    // A lockfile left behind by a killed client must not cost a wait.
    let services = &["RiotClientServices.exe"];
    let api = (!process::pids_named(services).is_empty())
        .then(RiotApi::from_lockfile)
        .flatten();
    quit_and_wait(api, services);
}

fn quit_and_wait(api: Option<RiotApi>, processes: &[&str]) {
    if api.is_some_and(|api| api.quit()) {
        wait_until(QUIT_TIMEOUT, || {
            process::pids_named(processes).is_empty().then_some(())
        });
    }
}

/// "Stay signed in" session; deleting it forces the sign-in form on next start.
fn forget_riot_session() {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let file =
            PathBuf::from(local).join(r"Riot Games\Riot Client\Data\RiotGamesPrivateSettings.yaml");
        let _ = std::fs::remove_file(file);
    }
}

fn run(req: &Request, p: &Progress, generation: u64) -> Result<(), LaunchError> {
    if let Some(busy) = game_state::detect() {
        return Err(LaunchError::Busy(busy));
    }
    if !req.client.is_file() {
        return Err(LaunchError::ClientNotFound);
    }
    let elevated = elevation::is_elevated();
    if !elevated && elevation::exe_forced_admin(&req.client) {
        return Err(LaunchError::NeedsAdmin);
    }

    p.step(Step::Close);
    quit_gracefully();
    // Whatever is left of the old session goes (client, lobbies, crash handlers,
    // an open game or one left hanging without a window); nobody is in a match
    // (checked above).
    process::kill_pids(&riot_processes(&req.client), 8_000);
    std::thread::sleep(Duration::from_millis(800));
    if !elevated && !process::pids_named(RIOT_CLIENT_PROCESSES).is_empty() {
        // A Riot Client started as administrator survives our close request.
        return Err(LaunchError::NeedsAdmin);
    }
    forget_riot_session();

    p.step(Step::Open);
    start_client(req)?;

    p.step(Step::Wait);
    let _com = ComGuard::init();
    let uia = Automation::new().ok();
    wait_until(WINDOW_TIMEOUT, riot_window).ok_or(LaunchError::WindowTimeout)?;
    let mut watch = CloseWatch::new();
    // The window may be recreated while the client boots, so re-resolve it on every poll.
    let form = match &uia {
        Some(uia) => wait_until(FORM_TIMEOUT, || {
            if let Err(e) = watch.check() {
                return Some(Err(e));
            }
            let hwnd = riot_window()?;
            uia.login_fields(hwnd).map(|f| Ok((hwnd, f)))
        })
        .transpose()?,
        None => None,
    };

    p.step(Step::SignIn);
    // The attempt the credentials go to; a changed one means they were refused.
    let sent = wait_until(ATTEMPT_TIMEOUT, || {
        let attempt = RiotApi::from_lockfile()?.sign_in_attempt()?;
        attempt.awaiting_credentials.then_some(attempt.id?)
    });
    match &form {
        Some((hwnd, fields)) => {
            // Another window grabbing the foreground mid-way stops typing (the
            // password must not land elsewhere); bring Riot back and start over.
            let mut attempts = 0;
            loop {
                attempts += 1;
                match sign_in_with_fields(*hwnd, fields, req) {
                    Err(LaunchError::FocusLost) if attempts < FOCUS_ATTEMPTS => {
                        std::thread::sleep(Duration::from_millis(700));
                    }
                    other => break other,
                }
            }
        }
        None => {
            // Accessibility tree unavailable: rely on the form's initial focus on the username box.
            let hwnd = riot_window().ok_or(LaunchError::ClientClosed)?;
            sign_in_blind(hwnd, req)
        }
    }
    .map_err(|e| match e {
        // A closed window can't be brought back to type into.
        LaunchError::FocusLost if !riot_open() => LaunchError::ClientClosed,
        e => e,
    })?;

    // Checked through the client's API: language-independent, and also covers a
    // two-factor code typed by the user.
    let submitted_at = Instant::now();
    let outcome = wait_until(LOGIN_TIMEOUT, || {
        let api = RiotApi::from_lockfile();
        let signed_in = || api.as_ref().is_some_and(RiotApi::signed_in);
        if signed_in() {
            return Some(Ok(()));
        }
        if let Err(e) = watch.check() {
            return Some(Err(e));
        }
        let refused = sent.as_deref().is_some_and(|sent| {
            api.as_ref()
                .and_then(RiotApi::sign_in_attempt)
                .is_some_and(|a| a.refused_since(sent))
        }) || (submitted_at.elapsed() > WRONG_PASSWORD_AFTER
            && form.is_some()
            && riot_window()
                .zip(uia.as_ref())
                .is_some_and(|(hwnd, u)| u.login_fields(hwnd).is_some()));
        // The page also starts a new attempt once signed in.
        refused.then(|| {
            if signed_in() {
                Ok(())
            } else {
                Err(LaunchError::LoginFailed)
            }
        })
    });
    outcome.unwrap_or(Err(LaunchError::LoginFailed))?;
    if let Some(puuid) = RiotApi::from_lockfile().and_then(|api| api.player()) {
        p.send(Event::SignedIn(puuid));
    }

    p.step(Step::Game);
    let running = || {
        process::first_running(req.game.client_processes).is_some()
            || window::has_window(&process::pids_named(req.game.game_processes))
    };
    // `--launch-product` may already be starting it. Riot Client waiting for
    // "Play" instead ends the wait early: it is asked once, then again on every
    // lifecycle phase change it pushes, or every `POLL` if it can't push.
    let mut phases = RiotApi::from_lockfile().and_then(|api| api.phase_changes());
    let awaits_play = || {
        RiotApi::from_lockfile()
            .is_some_and(|api| api.awaits_play(req.game.product, req.game.patchline))
    };
    let grace_end = Instant::now() + AUTO_LAUNCH_GRACE;
    let mut ask = true;
    loop {
        if running() {
            return Ok(());
        }
        if ask && awaits_play() {
            break;
        }
        let now = Instant::now();
        if now >= grace_end {
            break;
        }
        let nap = POLL.min(grace_end - now);
        ask = match phases.as_ref().map(|rx| rx.recv_timeout(nap)) {
            Some(Ok(())) => true,
            Some(Err(RecvTimeoutError::Timeout)) => false,
            Some(Err(RecvTimeoutError::Disconnected)) => {
                phases = None;
                true
            }
            None => {
                std::thread::sleep(nap);
                true
            }
        };
    }
    // Its reader stops with the next phase change (the game starting).
    drop(phases);
    // Otherwise press "Play" through the API, but never while the game is being
    // patched (see `PlayGate`).
    let mut gate = PlayGate::new(Instant::now());
    // Sent once the patch the user was asked to start in Riot Client shows up.
    let mut on_patching: Option<Event> = None;
    loop {
        if running() {
            return Ok(());
        }
        // Riot Client hides once it started the game, which may take a moment
        // to show its window.
        if process::first_running(req.game.game_processes).is_none() {
            watch.check()?;
        }
        if GENERATION.load(Ordering::SeqCst) != generation {
            return Err(LaunchError::Superseded);
        }
        if process::pids_named(RIOT_CLIENT_PROCESSES).is_empty() {
            return Err(LaunchError::GameLaunchFailed);
        }
        let api = RiotApi::from_lockfile();
        let patch = api
            .as_ref()
            .and_then(|a| a.patch_state(req.game.product, req.game.patchline))
            .as_deref()
            .and_then(Patch::of);
        match gate.next(patch, Instant::now()) {
            Play::Wait => {}
            Play::UpdateStarted => p.send(Event::Updating),
            Play::Update => {
                let requested = api
                    .as_ref()
                    .is_some_and(|a| a.update_product(req.game.product, req.game.patchline));
                if requested {
                    p.send(Event::Updating);
                } else {
                    on_patching = Some(Event::Updating);
                    p.send(Event::UpdateManual);
                }
            }
            Play::Install => {
                if !req.install {
                    confirm_install(p, generation)?;
                }
                let requested = api
                    .as_ref()
                    .is_some_and(|a| a.install_product(req.game.product, req.game.patchline));
                if requested {
                    p.send(Event::Installing);
                } else {
                    on_patching = Some(Event::Installing);
                    p.send(Event::InstallManual);
                }
            }
            Play::Press { last } => {
                if api.is_some_and(|a| a.launch_product(req.game.product, req.game.patchline)) {
                    return Ok(());
                }
                if last {
                    return Err(LaunchError::GameLaunchFailed);
                }
            }
        }
        // The user pressed Install / Update in Riot Client.
        if patch == Some(Patch::Patching)
            && let Some(e) = on_patching.take()
        {
            p.send(e);
        }
        std::thread::sleep(if gate.updating { UPDATE_POLL } else { POLL });
    }
}

/// Asks the dialog whether to install the game; blocks until it answers.
fn confirm_install(p: &Progress, generation: u64) -> Result<(), LaunchError> {
    let (tx, rx) = channel();
    p.send(Event::InstallNeeded(tx));
    loop {
        match rx.recv_timeout(UPDATE_POLL) {
            Ok(true) => return Ok(()),
            // A closed dialog drops the question unanswered.
            Ok(false) | Err(RecvTimeoutError::Disconnected) => {
                return Err(LaunchError::InstallDeclined);
            }
            Err(RecvTimeoutError::Timeout) => {
                if GENERATION.load(Ordering::SeqCst) != generation {
                    return Err(LaunchError::Superseded);
                }
            }
        }
    }
}

/// Settled patch state, as far as pressing buttons goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Patch {
    Ready,
    NotInstalled,
    /// An update is due but nothing is patching: Riot Client shows Update.
    UpdateDue,
    /// Downloading, repairing or installing dependencies.
    Patching,
}

impl Patch {
    /// `None` for transient states (see [`availability::from_patch_state`]).
    fn of(state: &str) -> Option<Self> {
        Some(match availability::from_patch_state(state)? {
            Availability::Ready => Patch::Ready,
            Availability::NotInstalled => Patch::NotInstalled,
            // The states Riot Client's own Play button turns into Update.
            Availability::NeedsUpdate
                if matches!(state, "OutOfDate" | "Paused" | "NeedsRepair") =>
            {
                Patch::UpdateDue
            }
            Availability::NeedsUpdate => Patch::Patching,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Play {
    Wait,
    /// Riot Client began updating the game; reported once.
    UpdateStarted,
    /// An update is due and nobody started it: start it, then wait it out.
    /// Requested once; a refused request is left to the user.
    Update,
    /// The game is not installed: install it, then wait as for an update.
    /// Reported once.
    Install,
    /// Press "Play"; `last` when the launch request window has run out.
    Press {
        last: bool,
    },
}

/// When to press "Play". Every launch request is another press, and pressing
/// while the game is being patched breaks the update, so an update is waited
/// out however long it takes. A client that never reports a settled patch
/// state is pressed after `PATCH_SETTLE` anyway, but not right after an update.
/// An update nobody started (`--launch-product` usually starts it, a paused
/// one stays paused) is requested once, and a missing game is installed once;
/// both are waited out the same way.
struct PlayGate {
    settle_until: Instant,
    updating: bool,
    installing: bool,
    update_requested: bool,
    /// From when to press and until when; fixed once the game is up to date.
    press_window: Option<(Instant, Instant)>,
}

impl PlayGate {
    fn new(now: Instant) -> Self {
        Self {
            settle_until: now + PATCH_SETTLE,
            updating: false,
            installing: false,
            update_requested: false,
            press_window: None,
        }
    }

    /// `patch` is the game's settled patch state, `None` while unknown.
    fn next(&mut self, patch: Option<Patch>, now: Instant) -> Play {
        match patch {
            Some(Patch::NotInstalled) => {
                if self.installing {
                    Play::Wait
                } else {
                    // The install then reads as an update: waited out, not reported again.
                    self.installing = true;
                    self.updating = true;
                    Play::Install
                }
            }
            Some(Patch::UpdateDue) => {
                if self.update_requested {
                    Play::Wait
                } else {
                    self.update_requested = true;
                    self.updating = true;
                    Play::Update
                }
            }
            Some(Patch::Patching) => {
                if self.updating {
                    Play::Wait
                } else {
                    self.updating = true;
                    Play::UpdateStarted
                }
            }
            None if self.updating || now < self.settle_until => Play::Wait,
            _ => {
                let updating = self.updating;
                let (from, until) = *self.press_window.get_or_insert_with(|| {
                    // Fresh from an update, the client may start the game itself.
                    let from = if updating {
                        now + AUTO_LAUNCH_GRACE
                    } else {
                        now
                    };
                    (from, from + LAUNCH_API_TIMEOUT)
                });
                if now < from {
                    Play::Wait
                } else {
                    Play::Press { last: now >= until }
                }
            }
        }
    }
}

/// Vanguard (anti-cheat) has to keep running; restarting it needs a reboot.
const VANGUARD: &[&str] = &["vgc.exe", "vgtray.exe", "vgm.exe"];

/// Running Riot processes other than Vanguard: known names, plus anything
/// started from the Riot Client folder or a game's install folder.
fn riot_processes(client: &Path) -> Vec<u32> {
    let known: Vec<&str> = RIOT_CLIENT_PROCESSES
        .iter()
        .copied()
        .chain(["LeagueCrashHandler.exe", "LeagueCrashHandler64.exe"])
        .chain(
            GAMES
                .iter()
                .flat_map(|g| g.client_processes.iter().chain(g.game_processes))
                .copied(),
        )
        .collect();
    let folder = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase() + "\\";
    let dirs: Vec<String> = client
        .parent()
        .map(Path::to_path_buf)
        .into_iter()
        .chain(GAMES.iter().filter_map(availability::install_dir))
        .map(|d| folder(&d))
        .collect();
    process::list()
        .into_iter()
        .filter(|p| !VANGUARD.iter().any(|v| p.name.eq_ignore_ascii_case(v)))
        .filter(|p| {
            known.iter().any(|n| p.name.eq_ignore_ascii_case(n))
                || process::image_path(p.pid).is_some_and(|path| {
                    let path = folder(&path);
                    dirs.iter().any(|d| path.starts_with(d.as_str()))
                })
        })
        .map(|p| p.pid)
        .collect()
}

/// Types into the focused field; aborts as soon as another window takes the
/// foreground.
fn type_guarded(hwnd: HWND, field: Option<&LoginFieldRef>, text: &str) -> Result<(), LaunchError> {
    let pid = window::pid_of(hwnd);
    if window::foreground_pid() != pid && !window::bring_to_front(hwnd) {
        return Err(LaunchError::FocusLost);
    }
    if let Some(el) = field {
        focus(el);
        std::thread::sleep(Duration::from_millis(150));
    }
    if window::foreground_pid() != pid {
        return Err(LaunchError::FocusLost);
    }
    input::clear_field();
    if !input::type_text_while(text, || window::foreground_pid() == pid) {
        return Err(LaunchError::FocusLost);
    }
    Ok(())
}

type LoginFieldRef = windows::Win32::UI::Accessibility::IUIAutomationElement;

fn sign_in_with_fields(hwnd: HWND, fields: &LoginFields, req: &Request) -> Result<(), LaunchError> {
    type_guarded(hwnd, Some(&fields.username), &req.username)?;
    type_guarded(hwnd, Some(&fields.password), &req.password)?;
    input::enter();
    Ok(())
}

fn sign_in_blind(hwnd: HWND, req: &Request) -> Result<(), LaunchError> {
    std::thread::sleep(Duration::from_secs(4));
    type_guarded(hwnd, None, &req.username)?;
    input::tab();
    type_guarded(hwnd, None, &req.password)?;
    input::enter();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const READY: Option<Patch> = Some(Patch::Ready);
    const UPDATE: Option<Patch> = Some(Patch::Patching);
    const DUE: Option<Patch> = Some(Patch::UpdateDue);
    const MISSING: Option<Patch> = Some(Patch::NotInstalled);

    #[test]
    fn idle_update_states_are_due_running_ones_are_patching() {
        for state in ["OutOfDate", "Paused", "NeedsRepair"] {
            assert_eq!(Patch::of(state), DUE, "{state}");
        }
        for state in ["Updating", "Repairing", "DependencyUpdate"] {
            assert_eq!(Patch::of(state), UPDATE, "{state}");
        }
        assert_eq!(Patch::of("NotInstalled"), MISSING);
        assert_eq!(Patch::of("CheckingForUpdate"), None);
    }

    #[test]
    fn due_update_is_requested_once_then_waited_out() {
        let t = Instant::now();
        let mut gate = PlayGate::new(t);
        assert_eq!(gate.next(DUE, t), Play::Update);
        // Still due while the request is picked up, then patching: no second request.
        assert_eq!(gate.next(DUE, t + POLL), Play::Wait);
        let hour = Duration::from_secs(3600);
        assert_eq!(gate.next(UPDATE, t + hour), Play::Wait);
        assert_eq!(gate.next(DUE, t + hour), Play::Wait);
        let done = t + hour * 2;
        assert_eq!(gate.next(READY, done), Play::Wait);
        assert_eq!(
            gate.next(READY, done + AUTO_LAUNCH_GRACE),
            Play::Press { last: false }
        );
    }

    #[test]
    fn paused_update_is_resumed_once() {
        let t = Instant::now();
        let mut gate = PlayGate::new(t);
        assert_eq!(gate.next(UPDATE, t), Play::UpdateStarted);
        assert_eq!(gate.next(Patch::of("Paused"), t + POLL), Play::Update);
        assert_eq!(gate.next(Patch::of("Paused"), t + POLL * 2), Play::Wait);
        assert_eq!(gate.next(UPDATE, t + POLL * 3), Play::Wait);
    }

    #[test]
    fn up_to_date_game_is_pressed_right_away() {
        let t = Instant::now();
        let mut gate = PlayGate::new(t);
        assert_eq!(gate.next(READY, t), Play::Press { last: false });
        let end = t + LAUNCH_API_TIMEOUT;
        assert_eq!(gate.next(READY, end), Play::Press { last: true });
    }

    #[test]
    fn update_is_waited_out_then_pressed() {
        let t = Instant::now();
        let mut gate = PlayGate::new(t);
        assert_eq!(gate.next(UPDATE, t), Play::UpdateStarted);
        // Hours of patching, with transient states in between: never pressed.
        let hour = Duration::from_secs(3600);
        assert_eq!(gate.next(UPDATE, t + hour), Play::Wait);
        assert_eq!(gate.next(None, t + hour * 2), Play::Wait);
        assert_eq!(gate.next(UPDATE, t + hour * 2), Play::Wait);
        // Up to date: the client gets a moment to start the game itself, then one press.
        let done = t + hour * 3;
        assert_eq!(gate.next(READY, done), Play::Wait);
        assert_eq!(
            gate.next(READY, done + AUTO_LAUNCH_GRACE),
            Play::Press { last: false }
        );
        let end = done + AUTO_LAUNCH_GRACE + LAUNCH_API_TIMEOUT;
        assert_eq!(gate.next(READY, end), Play::Press { last: true });
    }

    #[test]
    fn missing_game_is_installed_once_then_pressed() {
        let t = Instant::now();
        let mut gate = PlayGate::new(t);
        assert_eq!(gate.next(MISSING, t), Play::Install);
        // Still missing while the client gets going, then downloading for hours:
        // one install request, no update report, never pressed.
        assert_eq!(gate.next(MISSING, t + POLL), Play::Wait);
        let hour = Duration::from_secs(3600);
        assert_eq!(gate.next(None, t + hour), Play::Wait);
        assert_eq!(gate.next(UPDATE, t + hour), Play::Wait);
        assert_eq!(gate.next(MISSING, t + hour), Play::Wait);
        // Installed: same as after an update.
        let done = t + hour * 2;
        assert_eq!(gate.next(READY, done), Play::Wait);
        assert_eq!(
            gate.next(READY, done + AUTO_LAUNCH_GRACE),
            Play::Press { last: false }
        );
    }

    #[test]
    fn game_found_missing_after_an_update_is_installed() {
        let t = Instant::now();
        let mut gate = PlayGate::new(t);
        assert_eq!(gate.next(UPDATE, t), Play::UpdateStarted);
        assert_eq!(gate.next(MISSING, t + POLL), Play::Install);
        assert_eq!(gate.next(UPDATE, t + POLL * 2), Play::Wait);
    }

    #[test]
    fn unknown_patch_state_is_pressed_after_settling() {
        let t = Instant::now();
        let mut gate = PlayGate::new(t);
        assert_eq!(gate.next(None, t), Play::Wait);
        assert_eq!(
            gate.next(None, t + PATCH_SETTLE),
            Play::Press { last: false }
        );
    }
}
