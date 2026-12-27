//! Views return actions; [`App`] applies them.
//!
//! Layout: one centered content column, equal-width button pairs in dialog
//! footers, every control [`CONTROL_H`] tall.

mod accounts;
mod avatars;
mod backup_dialog;
mod editor;
mod gate;
mod hotkeys;
mod icons;
mod launch;
mod settings_dialog;
mod shell;
mod theme;
mod transfer_dialog;
mod tray;
mod updates;
mod widgets;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Id, Layout, Margin, Modal, Rect, RichText,
    Sense, Stroke, Ui, UiBuilder, pos2, vec2,
};
use zeroize::Zeroizing;

use crate::availability::{self, Availability, Snapshot};
use crate::game_state::{self, Busy, State as GameState};
use crate::games::{self, Game};
use crate::i18n::{self, I18n, LANGUAGES};
use crate::launcher::{self, Event, LaunchError, Step};
use crate::lol_settings::Transfers;
use crate::platform;
use crate::remember;
use crate::riot_api;
use crate::settings::Settings;
use crate::vault::{Account, KdfCost, MIN_MASTER_LEN, Vault, VaultError};
use icons::Icon;
use theme::{ACCENT, GREEN, SUCCESS, WARNING, bold, font, palette, rgb};
use widgets::*;

const AUTO_LOCK_CHOICES: [u32; 6] = [0, 5, 10, 15, 30, 60];
const CONTENT_W: f32 = 960.0;
const GATE_W: f32 = 400.0;
const MODAL_W: f32 = 420.0;
const ROW_H: f32 = 80.0;
const GAME_W: f32 = 230.0;
const PLAY_W: f32 = 136.0;

pub struct App {
    ctx: egui::Context,
    settings: Settings,
    tr: I18n,
    fonts: theme::Fonts,
    vault: Option<Vault>,
    vault_exists: bool,
    gate: Gate,
    search: String,
    editor: Option<Editor>,
    confirm_delete: Option<u64>,
    launch: Option<LaunchView>,
    settings_open: bool,
    backup: Option<backup_dialog::BackupView>,
    lol: Transfers,
    transfer: Option<transfer_dialog::TransferView>,
    /// "Transfer now": signing in to its targets one after another.
    transfer_run: Option<transfer_dialog::TransferRun>,
    updates: updates::Updates,
    /// Some while the close dialog is open; the bool is its "don't ask again" box.
    close_prompt: Option<bool>,
    client_path_edit: String,
    toast: Option<(String, Instant)>,
    last_activity: Instant,
    /// Account to launch right after unlocking (set when restarted as administrator).
    pending_launch: Option<u64>,
    /// Per-game install/update state, refreshed in the background.
    availability: Arc<Mutex<Snapshot>>,
    /// Queue/select/match state, refreshed in the background. Blocks switching.
    game_state: Arc<Mutex<GameState>>,
    /// Who Riot Client is signed in with (see [`riot_api::watch_player`]);
    /// marks that account in the list.
    player: Arc<Mutex<Option<String>>>,
    /// For title-bar colors and capture exclusion.
    hwnd: Option<windows::Win32::Foundation::HWND>,
    tray: Option<tray::Tray>,
    /// Set by tray Quit so the next close request exits instead of hiding.
    quitting: Arc<AtomicBool>,
    /// Whether the sign-in task exists; refreshed when settings open.
    autostart: bool,
    /// Keep the window hidden until then after a start at Windows sign-in
    /// (eframe shows the window after its first painted frame).
    hide_until: Option<Instant>,
    /// Global account shortcuts; `None` if their thread couldn't start.
    hotkeys: Option<platform::hotkey::Hotkeys>,
    /// Shortcuts are unregistered while the editor records a new one.
    hotkeys_paused: bool,
}

struct Gate {
    master: Zeroizing<String>,
    repeat: Zeroizing<String>,
    show: bool,
    error: Option<String>,
    task: Option<Receiver<Result<Vault, VaultError>>>,
    confirm_reset: bool,
    /// "Streamer mode is off" warning is up before creating the vault.
    confirm_streamer: bool,
    /// User saw that warning and chose to continue.
    streamer_ack: bool,
    remember: bool,
    /// Current task is the startup unlock with a remembered key.
    auto: bool,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            master: Zeroizing::default(),
            repeat: Zeroizing::default(),
            show: false,
            error: None,
            task: None,
            confirm_reset: false,
            confirm_streamer: false,
            streamer_ack: false,
            remember: true,
            auto: false,
        }
    }
}

struct Editor {
    id: Option<u64>,
    label: String,
    username: Zeroizing<String>,
    password: Zeroizing<String>,
    game: &'static str,
    avatar: u16,
    picking_avatar: bool,
    show_password: bool,
    error: Option<String>,
    hotkey: Option<platform::hotkey::Combo>,
    /// The shortcut field is waiting for keys.
    capturing: bool,
}

enum LaunchState {
    /// The game is not installed: install it? Asked before the launch starts
    /// (no reply channel), or by a run that found it missing after sign-in.
    ConfirmInstall(Option<std::sync::mpsc::Sender<bool>>),
    Running(Step),
    /// Signed in, waiting for Riot Client to finish updating the game;
    /// `manual` when the user has to press Update there.
    Updating {
        manual: bool,
    },
    /// Signed in, waiting for Riot Client to install the game; `manual` when
    /// the user has to press Install there.
    Installing {
        manual: bool,
    },
    Done(Instant),
    Failed(LaunchError),
}

struct LaunchView {
    account_id: u64,
    account_name: String,
    game: &'static Game,
    rx: Option<Receiver<Event>>,
    state: LaunchState,
}

enum EditorAction {
    None,
    Save,
    Cancel,
    Delete,
}

enum RowAction {
    Play(u64),
    Edit(u64),
    SetGame(u64, &'static str),
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Nickname, else the username. In streamer mode the nickname is partly
/// starred out and the username fully hidden.
fn display_name(a: &Account, streamer: bool) -> String {
    match (a.label.trim(), streamer) {
        ("", true) => "••••••".into(),
        ("", false) => a.username.clone(),
        (label, true) => mask_middle(label),
        (label, false) => label.to_owned(),
    }
}

fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "?".into(), |c| c.to_uppercase().collect())
}

fn vault_error(tr: &I18n, e: &VaultError) -> String {
    match e {
        VaultError::WrongPassword => tr.t("err_wrong_password").into(),
        VaultError::Corrupt => tr.t("err_vault_corrupt").into(),
        VaultError::OsBinding => tr.t("err_vault_os").into(),
        VaultError::Unsupported => tr.t("err_vault_unsupported").into(),
        VaultError::Io(io) => tr.tf("err_vault_io", &[("detail", &io.to_string())]),
    }
}

fn launch_error(tr: &I18n, e: &LaunchError) -> String {
    match e {
        LaunchError::ClientNotFound => tr.t("err_client_not_found").into(),
        LaunchError::Busy(b) => busy_text(tr, *b),
        LaunchError::WindowTimeout => tr.t("err_window_timeout").into(),
        LaunchError::FocusLost => tr.t("err_focus_lost").into(),
        LaunchError::LoginFailed => tr.t("err_login_failed").into(),
        LaunchError::ClientClosed => tr.t("err_client_closed").into(),
        LaunchError::NeedsAdmin => tr.t("err_needs_admin").into(),
        // `Superseded` and `InstallDeclined` never reach a dialog; they map
        // here for completeness.
        LaunchError::GameLaunchFailed | LaunchError::Superseded | LaunchError::InstallDeclined => {
            tr.t("err_game_launch_failed").into()
        }
        LaunchError::Other(d) => tr.tf("err_launch_other", &[("detail", d)]),
    }
}

fn busy_text(tr: &I18n, b: Busy) -> String {
    tr.tf(b.message_key(), &[("game", b.game())])
}

/// Enter pressed while `r` had focus.
fn submitted(ui: &Ui, r: &egui::Response) -> bool {
    r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

#[derive(Clone, Copy)]
enum LangChoice {
    Auto,
    Fixed(&'static str),
}

/// `auto`: the app follows the Windows language. `tr` is the active language
/// either way.
fn language_picker(ui: &mut Ui, tr: &I18n, auto: bool, width: f32) -> Option<LangChoice> {
    let current = tr.code();
    let native = LANGUAGES
        .iter()
        .find(|l| l.code == current)
        .map_or("English", |l| l.native);
    let shown = if auto {
        format!("{native}  ·  {}", tr.t("language_auto_short"))
    } else {
        native.to_owned()
    };
    let mut picked = None;
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(14.0, 12.0);
        let r = egui::ComboBox::from_id_salt("language")
            // Room for the globe painted over the left padding below.
            .selected_text(RichText::new(format!("      {shown}")).font(font(14.0)))
            .width(width)
            .height(460.0)
            .show_ui(ui, |ui| {
                let auto_item = egui::Button::selectable(
                    auto,
                    RichText::new(tr.t("language_auto")).font(bold(14.5)),
                )
                .min_size(vec2(width - 12.0, 34.0));
                if ui.add(auto_item).clicked() {
                    picked = Some(LangChoice::Auto);
                }
                ui.separator();
                for l in LANGUAGES {
                    let item = egui::Button::selectable(
                        !auto && l.code == current,
                        RichText::new(l.native).font(font(14.5)),
                    )
                    .min_size(vec2(width - 12.0, 32.0));
                    if ui.add(item).clicked() {
                        picked = Some(LangChoice::Fixed(l.code));
                    }
                }
            });
        let rect = r.response.rect;
        let globe =
            Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), vec2(16.0, 16.0));
        icons::paint(ui.painter(), Icon::Globe, globe, palette().muted);
    });
    picked
}

fn hero_icon(ui: &mut Ui, icon: Icon, ring: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(84.0, 84.0), Sense::hover());
    let p = ui.painter();
    p.circle_filled(rect.center(), 42.0, palette().surface);
    p.circle_stroke(rect.center(), 41.0, Stroke::new(1.0, palette().border));
    p.circle_stroke(
        rect.center(),
        34.0,
        Stroke::new(1.0, ring.gamma_multiply(0.35)),
    );
    icons::paint(
        p,
        icon,
        Rect::from_center_size(rect.center(), vec2(34.0, 34.0)),
        ring,
    );
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let settings = Settings::load();
        let lang = settings
            .language
            .clone()
            .unwrap_or_else(|| i18n::match_locale(&platform::user_locale()).to_owned());
        let tr = I18n::new(&lang);
        let fonts = theme::Fonts::load();
        cc.egui_ctx.set_fonts(fonts.definitions(tr.code()));
        theme::apply_style(&cc.egui_ctx, settings.light_theme);
        let hwnd = platform::window::hwnd_of(cc);
        let quitting = Arc::new(AtomicBool::new(false));
        let tray = tray::Tray::create(&cc.egui_ctx, &tr, quitting.clone());
        let ctx = cc.egui_ctx.clone();
        platform::single_instance::listen(move || tray::show(&ctx));
        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            updates: updates::Updates::start(&cc.egui_ctx),
            client_path_edit: settings.riot_client_path.clone().unwrap_or_default(),
            settings,
            tr,
            fonts,
            vault: None,
            vault_exists: Vault::exists(&crate::paths::vault_file()),
            gate: Gate::default(),
            search: String::new(),
            editor: None,
            confirm_delete: None,
            launch: None,
            settings_open: false,
            backup: None,
            lol: {
                let ctx = cc.egui_ctx.clone();
                Transfers::start(move || ctx.request_repaint())
            },
            transfer: None,
            transfer_run: None,
            close_prompt: None,
            toast: None,
            last_activity: Instant::now(),
            pending_launch: std::env::args()
                .skip_while(|a| a != "--launch")
                .nth(1)
                .and_then(|id| id.parse().ok()),
            availability: {
                let ctx = cc.egui_ctx.clone();
                availability::watch(move || ctx.request_repaint())
            },
            game_state: {
                let ctx = cc.egui_ctx.clone();
                game_state::watch(move || ctx.request_repaint())
            },
            player: {
                let ctx = cc.egui_ctx.clone();
                riot_api::watch_player(move || ctx.request_repaint())
            },
            hwnd,
            tray,
            quitting,
            autostart: {
                std::thread::spawn(platform::autostart::refresh);
                platform::autostart::is_enabled()
            },
            hide_until: std::env::args()
                .any(|a| a == platform::autostart::TRAY_ARG)
                .then(|| Instant::now() + Duration::from_millis(1500)),
            hotkeys: {
                let ctx = cc.egui_ctx.clone();
                platform::hotkey::Hotkeys::start(move || ctx.request_repaint())
            },
            hotkeys_paused: false,
        };
        if app.vault_exists
            && let Some(key) = remember::load()
        {
            app.never_auto_lock();
            app.auto_unlock(key);
        }
        app.register_hotkeys();
        // Window isn't shown yet; styling it now avoids a white title-bar flash.
        app.apply_window_chrome();
        app
    }
    /// Unlocks with the key remembered on this PC, off the UI thread.
    fn auto_unlock(&mut self, key: Zeroizing<[u8; 32]>) {
        let path = crate::paths::vault_file();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Vault::open_with_key(&path, &key));
            ctx.request_repaint();
        });
        self.gate.task = Some(rx);
        self.gate.auto = true;
    }

    fn streamer(&self) -> bool {
        self.settings.streamer_mode == Some(true)
    }

    fn set_streamer(&mut self, on: bool) {
        self.settings.streamer_mode = Some(on);
        self.settings.save();
        self.apply_window_chrome();
    }

    /// Title-bar colors for the theme; in streamer mode also hides the window
    /// from screen capture.
    fn apply_window_chrome(&self) {
        let Some(hwnd) = self.hwnd else { return };
        let p = theme::palette();
        let c = |c: Color32| [c.r(), c.g(), c.b()];
        platform::window::style_title_bar(
            hwnd,
            !theme::is_light(),
            c(p.bg),
            c(p.text),
            c(p.border),
        );
        platform::window::set_capture_hidden(hwnd, self.streamer());
    }

    fn set_light_theme(&mut self, light: bool) {
        self.settings.light_theme = light;
        self.settings.save();
        theme::apply_style(&self.ctx, light);
        self.apply_window_chrome();
    }

    /// Pushes the account list to the tray menu and handles picks from it.
    fn sync_tray(&mut self, ctx: &egui::Context) {
        let streamer = self.streamer();
        let list = match &self.vault {
            None => tray::AccountList::Locked,
            Some(v) => tray::AccountList::Accounts {
                items: v
                    .data
                    .accounts
                    .iter()
                    .map(|a| {
                        (
                            a.id,
                            format!(
                                "{}  —  {}",
                                display_name(a, streamer),
                                games::by_id(&a.game).name
                            ),
                        )
                    })
                    .collect(),
                blocked: self.play_block(),
            },
        };
        let Some(tray) = &mut self.tray else { return };
        tray.set_accounts(list);
        let picked = tray.picks.try_iter().last();
        if let Some(id) = picked {
            self.launch_from_background(ctx, id);
        }
    }

    fn availability_snapshot(&self) -> Snapshot {
        self.availability
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    fn game_state(&self) -> GameState {
        *self.game_state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn player(&self) -> Option<String> {
        self.player
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn busy(&self) -> Option<Busy> {
        match self.game_state() {
            GameState::Busy(b) => Some(b),
            GameState::Checking | GameState::Free => None,
        }
    }

    /// Why all Play buttons are disabled, if they are: queue/select/match, or the
    /// first check after start hasn't finished.
    fn play_block(&self) -> Option<String> {
        match self.game_state() {
            GameState::Busy(b) => Some(busy_text(&self.tr, b)),
            GameState::Checking => Some(self.tr.t("checking_game").to_owned()),
            GameState::Free => None,
        }
    }

    fn set_language(&mut self, choice: LangChoice) {
        let code = match choice {
            LangChoice::Auto => i18n::match_locale(&platform::user_locale()),
            LangChoice::Fixed(code) => code,
        };
        self.tr = I18n::new(code);
        self.settings.language = match choice {
            LangChoice::Auto => None,
            LangChoice::Fixed(code) => Some(code.to_owned()),
        };
        self.settings.save();
        self.ctx.set_fonts(self.fonts.definitions(code));
        if let Some(t) = &mut self.tray {
            t.set_language(&self.tr);
        }
    }

    fn toast(&mut self, msg: String) {
        self.toast = Some((msg, Instant::now()));
    }

    fn persist(&mut self) {
        if let Some(Err(e)) = self.vault.as_ref().map(Vault::save) {
            let msg = vault_error(&self.tr, &e);
            self.toast(msg);
        }
    }

    fn lock(&mut self) {
        self.vault = None;
        self.editor = None;
        self.confirm_delete = None;
        self.settings_open = false;
        self.backup = None;
        self.transfer = None;
        self.transfer_run = None;
        self.search.clear();
        self.gate = Gate::default();
    }

    fn poll_tasks(&mut self) {
        if let Some(rx) = &self.gate.task {
            match rx.try_recv() {
                Ok(Ok(vault)) => {
                    if !self.gate.auto {
                        if self.gate.remember {
                            match remember::save(vault.key()) {
                                Ok(()) => self.never_auto_lock(),
                                Err(e) => self.toast(
                                    self.tr.tf("err_vault_io", &[("detail", &e.to_string())]),
                                ),
                            }
                        } else {
                            remember::forget();
                        }
                    }
                    self.vault = Some(vault);
                    // Accounts saved before avatars existed get one now.
                    let mut assigned = false;
                    for a in self
                        .vault
                        .iter_mut()
                        .flat_map(|v| v.data.accounts.iter_mut())
                    {
                        if a.avatar.is_none() {
                            a.avatar = Some(avatars::random());
                            assigned = true;
                        }
                    }
                    if assigned {
                        self.persist();
                    }
                    self.vault_exists = true;
                    self.gate = Gate::default();
                    self.last_activity = Instant::now();
                    self.prune_hotkeys();
                    if let Some(id) = self.pending_launch.take() {
                        self.start_launch(id);
                    }
                }
                Ok(Err(e)) => {
                    if self.gate.auto {
                        // remembered key no longer fits (vault was reset), ask for the password
                        remember::forget();
                        self.gate = Gate::default();
                    } else {
                        self.gate.error = Some(vault_error(&self.tr, &e));
                        self.gate.task = None;
                        self.gate.master.clear();
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.gate.task = None,
            }
        }

        let mut finished: Option<u64> = None;
        let mut signed_in: Option<(u64, String)> = None;
        if let Some(view) = &mut self.launch {
            while let Some(ev) = view.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
                match ev {
                    Event::Step(s) => view.state = LaunchState::Running(s),
                    Event::SignedIn(puuid) => signed_in = Some((view.account_id, puuid)),
                    Event::Updating | Event::UpdateManual => {
                        // Signed in: the account is in use even if the dialog
                        // is closed before the update finishes.
                        let manual = matches!(ev, Event::UpdateManual);
                        view.state = LaunchState::Updating { manual };
                        finished = Some(view.account_id);
                    }
                    Event::InstallNeeded(reply) => {
                        view.state = LaunchState::ConfirmInstall(Some(reply));
                    }
                    Event::Installing | Event::InstallManual => {
                        let manual = matches!(ev, Event::InstallManual);
                        view.state = LaunchState::Installing { manual };
                        finished = Some(view.account_id);
                    }
                    Event::Done => {
                        view.state = LaunchState::Done(Instant::now());
                        view.rx = None;
                        finished = Some(view.account_id);
                    }
                    Event::Failed(e) => {
                        view.state = LaunchState::Failed(e);
                        view.rx = None;
                    }
                }
            }
            if let LaunchState::Done(at) = view.state {
                if at.elapsed() > Duration::from_secs(3) {
                    self.launch = None;
                } else {
                    self.ctx.request_repaint_after(Duration::from_millis(250));
                }
            }
        }
        if let Some((id, puuid)) = &signed_in {
            self.lol.identify(*id, puuid);
        }
        if let (Some((id, puuid)), Some(vault)) = (signed_in, &mut self.vault)
            && let Some(a) = vault.data.accounts.iter_mut().find(|a| a.id == id)
            && a.puuid.as_ref() != Some(&puuid)
        {
            a.puuid = Some(puuid);
            self.persist();
        }
        if let (Some(id), Some(vault)) = (finished, &mut self.vault) {
            if let Some(a) = vault.data.accounts.iter_mut().find(|a| a.id == id) {
                a.last_used = now_unix();
            }
            self.persist();
        }
    }

    fn auto_lock(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| !i.events.is_empty() || i.pointer.is_moving()) {
            self.last_activity = Instant::now();
        }
        let minutes = self.settings.auto_lock_minutes;
        let busy =
            self.launch.as_ref().is_some_and(|l| l.rx.is_some()) || self.transfer_run.is_some();
        if self.vault.is_some() && minutes > 0 && !busy {
            if self.last_activity.elapsed() > Duration::from_secs(u64::from(minutes) * 60) {
                self.lock();
            } else {
                self.ctx.request_repaint_after(Duration::from_secs(20));
            }
        }
    }
}

/// Tooltip reason for a game that is not installed or needs an update.
fn status_fn<'a>(tr: &'a I18n, snapshot: Snapshot) -> impl Fn(&Game) -> Option<&'a str> + 'a {
    move |g: &Game| -> Option<&'a str> {
        match snapshot.get(g.id) {
            Some(Availability::NotInstalled) => Some(tr.t("status_not_installed")),
            Some(Availability::NeedsUpdate) => Some(tr.t("status_needs_update")),
            _ => None,
        }
    }
}

impl eframe::App for App {
    /// Runs every frame, and also while the window is hidden in the tray.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_update();
        // Nothing may start that the restart into an update would cut short.
        let starting_up = self.updates.starting_up();
        if !starting_up {
            self.poll_tasks();
            self.poll_backup();
            self.poll_transfers();
            self.auto_lock(ctx);
        }
        // eframe shows the window after its first painted frame; keep hiding it
        // for a moment so a Windows-sign-in start ends up only in the tray.
        if let Some(until) = self.hide_until {
            if Instant::now() < until {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                ctx.request_repaint_after(Duration::from_millis(100));
            } else {
                self.hide_until = None;
            }
        }
        if !starting_up {
            self.sync_tray(ctx);
            self.poll_hotkeys(ctx);
        }
        if !self.quitting.load(Ordering::SeqCst) && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.tray.is_none() || starting_up {
                self.quit();
            } else if self.settings.ask_on_close {
                self.close_prompt = Some(false);
                tray::show(ctx);
            } else if self.settings.close_to_tray {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            } else {
                self.quit();
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        if self.updates.starting_up() {
            egui::CentralPanel::no_frame()
                .frame(Frame::new().fill(palette().bg))
                .show(ui, |ui| self.update_screen(ui));
            return;
        }
        // Screens without their own list scroll get a page scrollbar at the window
        // edge, outside the page margins, so it can't overlap content.
        let page_scroll = self
            .vault
            .as_ref()
            .is_none_or(|v| v.data.accounts.is_empty());
        egui::CentralPanel::no_frame()
            .frame(Frame::new().fill(palette().bg))
            .show(ui, |ui| {
                if page_scroll {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.page(ui));
                } else {
                    self.page(ui);
                }
            });

        if self.vault_exists && self.settings.streamer_mode.is_none() && self.gate.task.is_none() {
            self.streamer_question_dialog();
        }
        self.editor_dialog();
        self.avatar_dialog();
        self.delete_dialog();
        self.settings_dialog();
        self.backup_dialog();
        self.transfer_dialog();
        self.transfer_run_dialog();
        self.launch_dialog();
        self.toast_overlay();
        self.close_dialog();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        palette().bg.to_normalized_gamma_f32()
    }
}

#[cfg(test)]
mod tests {
    use super::mask_middle;

    #[test]
    fn streamer_mode_stars_out_the_middle_of_nicknames() {
        assert_eq!(mask_middle("Radiance"), "Ra****ce");
        assert_eq!(mask_middle("Smurf"), "S***f");
        assert_eq!(mask_middle("Ana hesap"), "An* ***ap");
        assert_eq!(mask_middle("Oğuz"), "O**z");
        assert_eq!(mask_middle("Ali"), "A**");
        assert_eq!(mask_middle("X"), "X");
    }
}
