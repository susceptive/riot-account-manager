use std::sync::atomic::AtomicU64;
use std::sync::mpsc::channel;

use super::*;
use crate::update::{self, Release};

/// Looked up again after this long, for apps left running in the tray.
const RECHECK: Duration = Duration::from_secs(6 * 60 * 60);
/// A background update waits for this long without input, so the window doesn't
/// restart under the user's cursor.
const IDLE_BEFORE_INSTALL: Duration = Duration::from_secs(60);
/// The app opens without the update if GitHub takes longer than this to answer
/// at startup, or the download longer than [`STARTUP_DOWNLOAD`]; it then goes
/// on in the background.
const STARTUP_CHECK: Duration = Duration::from_secs(8);
const STARTUP_DOWNLOAD: Duration = Duration::from_secs(60);

struct Download {
    result: Receiver<Result<(), String>>,
    received: Arc<AtomicU64>,
}

pub(super) struct Updates {
    /// Result of each background check, the first right at startup.
    checked: Receiver<Option<Release>>,
    available: Option<Release>,
    download: Option<Download>,
    /// `available` is downloaded and verified.
    ready: bool,
    /// "Update now" was pressed: install as soon as the download is ready.
    install_now: bool,
    /// The download of `available` was started. Each check resets it, so a
    /// failed one is retried after [`RECHECK`] instead of every frame.
    tried: bool,
    /// The update screen is up in place of the app until then.
    startup_until: Option<Instant>,
}

impl Updates {
    pub(super) fn start(ctx: &egui::Context) -> Self {
        let (tx, checked) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // Before the first check, so it can't race this run's own download.
            update::remove_leftovers();
            loop {
                if tx.send(update::available()).is_err() {
                    return;
                }
                ctx.request_repaint();
                std::thread::sleep(RECHECK);
            }
        });
        // Restarted by an update or to launch an account: straight in.
        let restarted = std::env::args().any(|a| a == update::UPDATED_ARG || a == "--launch");
        Self {
            checked,
            available: None,
            download: None,
            ready: false,
            install_now: false,
            tried: false,
            startup_until: (!restarted).then(|| Instant::now() + STARTUP_CHECK),
        }
    }

    /// Still looking for or fetching an update before the app opens.
    pub(super) fn starting_up(&self) -> bool {
        self.startup_until.is_some()
    }
}

impl App {
    /// Shown instead of the app while [`Updates::starting_up`].
    pub(super) fn update_screen(&self, ui: &mut Ui) {
        ui.add_space(((ui.available_height() - 190.0) / 2.0).max(0.0));
        ui.vertical_centered(|ui| {
            logo(ui, 84.0);
            ui.add_space(18.0);
            let progress = self
                .updates
                .download
                .as_ref()
                .zip(self.updates.available.as_ref());
            let key = if progress.is_some() {
                "update_downloading"
            } else {
                "update_checking"
            };
            ui.label(RichText::new(self.tr.t(key)).font(font(15.5)));
            ui.add_space(12.0);
            match progress {
                Some((download, release)) => {
                    let received = download.received.load(Ordering::Relaxed);
                    ui.add(
                        egui::ProgressBar::new(received as f32 / release.size.max(1) as f32)
                            .desired_width(260.0)
                            .desired_height(8.0)
                            .fill(ACCENT),
                    );
                }
                None => {
                    ui.add(egui::Spinner::new().size(22.0).color(ACCENT));
                }
            }
        });
        // The progress bar doesn't animate on its own.
        self.ctx.request_repaint_after(Duration::from_millis(50));
    }

    pub(super) fn update_banner(&mut self, ui: &mut Ui) {
        let Some(version) = self.updates.available.as_ref().map(|r| r.version.clone()) else {
            return;
        };
        let mut start = false;
        Frame::new()
            .fill(ACCENT.gamma_multiply(0.10))
            .stroke(Stroke::new(1.0, ACCENT.gamma_multiply(0.40)))
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.set_height(36.0);
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let (ir, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                    icons::paint(ui.painter(), Icon::Download, ir, ACCENT);
                    let text = self.tr.tf("update_available", &[("version", &version)]);
                    ui.label(RichText::new(text).font(font(14.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let muted = |ui: &mut Ui, key: &str| {
                            ui.label(
                                RichText::new(self.tr.t(key))
                                    .font(font(14.0))
                                    .color(palette().muted),
                            );
                        };
                        if self.updates.install_now {
                            muted(ui, "update_downloading");
                        } else {
                            start = primary_button(ui, self.tr.t("update_now"), ACCENT, 0.0, 36.0)
                                .clicked();
                            if self.updates.ready {
                                muted(ui, "update_auto_ready");
                            }
                        }
                    });
                });
            });
        ui.add_space(10.0);
        if start {
            self.updates.install_now = true;
            self.ctx.request_repaint();
        }
    }

    /// Runs every frame, also while hidden in the tray: downloads a new version
    /// and restarts into it, right away at startup or when asked to, else once
    /// the app is idle.
    pub(super) fn poll_update(&mut self) {
        let u = &mut self.updates;
        for release in u.checked.try_iter() {
            let Some(release) = release else {
                u.startup_until = None;
                continue;
            };
            if u.available.as_ref() != Some(&release) {
                // A newer release than the one being fetched or waiting.
                u.download = None;
                u.ready = false;
            }
            u.startup_until = u.startup_until.map(|_| Instant::now() + STARTUP_DOWNLOAD);
            u.available = Some(release);
            u.tried = false;
        }

        if let Some(download) = &u.download {
            let result = match download.result.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("download failed".to_owned())),
            };
            if let Some(result) = result {
                u.download = None;
                match result {
                    Ok(()) => u.ready = true,
                    Err(e) => {
                        u.install_now = false;
                        u.startup_until = None;
                        self.toast(self.tr.tf("err_update", &[("detail", &e)]));
                    }
                }
            }
        }

        let u = &mut self.updates;
        if let Some(release) = &u.available
            && u.download.is_none()
            && !u.ready
            && (u.install_now || !u.tried)
        {
            u.tried = true;
            let (tx, result) = channel();
            let received = Arc::new(AtomicU64::new(0));
            let ctx = self.ctx.clone();
            let release = release.clone();
            let progress = received.clone();
            std::thread::spawn(move || {
                let _ = tx.send(update::download(&release, &progress));
                ctx.request_repaint();
            });
            u.download = Some(Download { result, received });
        }

        if let Some(until) = u.startup_until {
            if Instant::now() >= until {
                u.startup_until = None;
            } else {
                // Also while hidden in the tray, where nothing else repaints.
                self.ctx.request_repaint_after(Duration::from_millis(250));
            }
        }

        if !self.updates.ready {
            return;
        }
        if !self.updates.install_now && !self.updates.starting_up() && !self.quiet_for_update() {
            self.ctx.request_repaint_after(Duration::from_secs(30));
            return;
        }
        let Some(release) = self.updates.available.clone() else {
            return;
        };
        self.updates.ready = false;
        self.updates.install_now = false;
        let tray = self.hide_until.is_some()
            || self.hwnd.is_some_and(|h| !platform::window::is_visible(h));
        match update::install(&release, tray) {
            // The new version is waiting for this one to exit.
            Ok(()) => self.quit(),
            Err(e) => {
                self.updates.startup_until = None;
                self.toast(self.tr.tf("err_update", &[("detail", &e)]));
            }
        }
    }

    /// Nothing a restart would cut short: no sign-in running or queued, no
    /// account being edited, no backup or unlock in progress, and no input for
    /// a while.
    fn quiet_for_update(&self) -> bool {
        self.launch.as_ref().is_none_or(|l| l.rx.is_none())
            && self.pending_launch.is_none()
            && self.editor.is_none()
            && self.backup.is_none()
            && self.transfer.is_none()
            && self.transfer_run.is_none()
            && self.gate.task.is_none()
            && self.last_activity.elapsed() > IDLE_BEFORE_INSTALL
    }
}
