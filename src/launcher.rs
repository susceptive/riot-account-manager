//! Account switch, sign-in and game launch, run on a worker thread.
//!
//! 1. Refuse if queued, in select or in a match (see [`crate::game_state`]).
//! 2. Close Riot Client and game lobbies, drop the remembered Riot session.
//! 3. Start Riot Client with `--launch-product`.
//! 4. Find the sign-in form via UI Automation and type the credentials.
//! 5. Confirm sign-in through the client's local API.
//! 6. Start the game through the same API unless it is already starting, or
//!    leave it to the player while Riot Client is updating it.
//!
//! Keys are only sent while the Riot Client window is in the foreground; if
//! focus moves elsewhere, sign-in aborts so the password can't land in another
//! window.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, Sender, channel};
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
/// Password box still visible this long after submit = credentials rejected.
const WRONG_PASSWORD_AFTER: Duration = Duration::from_secs(20);
/// Lets `--launch-product` start the game on its own after sign-in.
const AUTO_LAUNCH_GRACE: Duration = Duration::from_secs(6);
/// Keep asking the client to launch while it finishes loading.
const LAUNCH_API_TIMEOUT: Duration = Duration::from_secs(45);
/// Wait this long for a transient patch state (`CheckingForUpdate`, ...) to
/// settle before pressing "Play" without knowing it.
const PATCH_SETTLE: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(400);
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
    /// Riot Client runs as administrator, so this app must be elevated too.
    NeedsAdmin,
    /// Signed in, but the client never accepted the launch request.
    GameLaunchFailed,
    Other(String),
}

/// How a successful run ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Started,
    /// Signed in, but Riot Client is updating (or installing) the game, so
    /// "Play" is left to the player: pressing it mid-update interrupts the patch.
    Updating,
}

pub enum Event {
    Step(Step),
    Done(Outcome),
    Failed(LaunchError),
}

pub struct Request {
    pub client: PathBuf,
    pub username: Zeroizing<String>,
    pub password: Zeroizing<String>,
    pub game: &'static Game,
}

/// Path registered by the Riot installer, else the default install path.
pub fn detect_client() -> Option<PathBuf> {
    let installs = crate::paths::riot_program_data().join("RiotClientInstalls.json");
    let registered = std::fs::read(installs)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| {
            ["rc_default", "rc_live", "rc_beta"]
                .iter()
                .filter_map(|k| v.get(k)?.as_str().map(PathBuf::from))
                .find(|p| p.is_file())
        });
    registered.or_else(|| Some(PathBuf::from(DEFAULT_CLIENT)).filter(|p| p.is_file()))
}

pub fn resolve_client(override_path: Option<&str>) -> Option<PathBuf> {
    match override_path {
        Some(p) if Path::new(p).is_file() => Some(PathBuf::from(p)),
        _ => detect_client(),
    }
}

pub fn spawn(req: Request, notify: impl Fn() + Send + 'static) -> Receiver<Event> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let progress = Progress {
            tx,
            notify: &notify,
        };
        let result = run(&req, &progress);
        progress.send(match result {
            Ok(outcome) => Event::Done(outcome),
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

/// "Stay signed in" session; deleting it forces the sign-in form on next start.
fn forget_riot_session() {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let file =
            PathBuf::from(local).join(r"Riot Games\Riot Client\Data\RiotGamesPrivateSettings.yaml");
        let _ = std::fs::remove_file(file);
    }
}

fn run(req: &Request, p: &Progress) -> Result<Outcome, LaunchError> {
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
    // The whole old session goes (client, lobbies, crash handlers, an open game
    // or one left hanging without a window); nobody is in a match (checked above).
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
    // The window may be recreated while the client boots, so re-resolve it on every poll.
    let form = uia.as_ref().and_then(|uia| {
        wait_until(FORM_TIMEOUT, || {
            let hwnd = riot_window()?;
            uia.login_fields(hwnd).map(|f| (hwnd, f))
        })
    });

    p.step(Step::SignIn);
    let hwnd = match &form {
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
                    other => break other?,
                }
            }
            *hwnd
        }
        None => {
            // Accessibility tree unavailable: rely on the form's initial focus on the username box.
            let hwnd = riot_window().ok_or(LaunchError::WindowTimeout)?;
            sign_in_blind(hwnd, req)?;
            hwnd
        }
    };

    // Checked through the client's API: language-independent, and also covers a
    // two-factor code typed by the user.
    let submitted_at = Instant::now();
    let signed_in = wait_until(LOGIN_TIMEOUT, || {
        if RiotApi::from_lockfile().is_some_and(|api| api.signed_in()) {
            return Some(true);
        }
        let rejected = submitted_at.elapsed() > WRONG_PASSWORD_AFTER
            && form.is_some()
            && uia
                .as_ref()
                .is_some_and(|u| u.login_fields(riot_window().unwrap_or(hwnd)).is_some());
        rejected.then_some(false)
    });
    if signed_in != Some(true) {
        return Err(LaunchError::LoginFailed);
    }

    p.step(Step::Game);
    let running = || {
        process::first_running(req.game.client_processes).is_some()
            || window::has_window(&process::pids_named(req.game.game_processes))
    };
    // `--launch-product` may already be starting it.
    if wait_until(AUTO_LAUNCH_GRACE, || running().then_some(())).is_some() {
        return Ok(Outcome::Started);
    }
    // Otherwise press "Play" through the API, but never while the game is being
    // patched: every request is another press, and pressing during an update
    // breaks it. A client that never reports a settled patch state is pressed
    // after `PATCH_SETTLE` anyway.
    let settle_until = Instant::now() + PATCH_SETTLE;
    wait_until(LAUNCH_API_TIMEOUT, || {
        if running() {
            return Some(Outcome::Started);
        }
        let api = RiotApi::from_lockfile()?;
        let patch = api
            .patch_state(req.game.product, req.game.patchline)
            .as_deref()
            .and_then(availability::from_patch_state);
        match patch {
            Some(Availability::NeedsUpdate | Availability::NotInstalled) => {
                Some(Outcome::Updating)
            }
            None if Instant::now() < settle_until => None,
            _ => api
                .launch_product(req.game.product, req.game.patchline)
                .then_some(Outcome::Started),
        }
    })
    .ok_or(LaunchError::GameLaunchFailed)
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
