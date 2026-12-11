use std::path::PathBuf;
use std::sync::mpsc::channel;

use super::*;
use crate::update::{self, Install, Release};

/// Looked up again after this long, for apps left running in the tray.
const RECHECK: Duration = Duration::from_secs(6 * 60 * 60);
/// An automatic update waits for this long without input, so the window doesn't
/// restart under the user's cursor.
const IDLE_BEFORE_INSTALL: Duration = Duration::from_secs(60);

pub(super) struct Updates {
    /// Newer releases from the background check, sent again every [`RECHECK`].
    found: Receiver<Release>,
    available: Option<Release>,
    download: Option<Receiver<Result<PathBuf, String>>>,
    /// Verified installer of `available`.
    ready: Option<PathBuf>,
    /// "Update now" was pressed: install as soon as the download is ready.
    install_now: bool,
    /// An automatic download of `available` was started. Each check resets it,
    /// so a failed one is retried after [`RECHECK`] instead of every frame.
    auto_tried: bool,
}

impl Updates {
    pub(super) fn start(ctx: &egui::Context) -> Self {
        let (tx, found) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // Before the first check, so it can't race this run's own download.
            update::remove_leftovers();
            loop {
                if let Some(release) = update::available() {
                    if tx.send(release).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
                std::thread::sleep(RECHECK);
            }
        });
        Self {
            found,
            available: None,
            download: None,
            ready: None,
            install_now: false,
            auto_tried: false,
        }
    }
}

impl App {
    pub(super) fn update_banner(&mut self, ui: &mut Ui) {
        let Some(version) = self.updates.available.as_ref().map(|r| r.version.clone()) else {
            return;
        };
        let waiting = self.settings.auto_update && self.updates.ready.is_some();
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
                            if waiting {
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

    /// Runs every frame, also while hidden in the tray: downloads the update
    /// when asked to or when automatic updates are on, then starts the
    /// installer and quits.
    pub(super) fn poll_update(&mut self) {
        let u = &mut self.updates;
        for release in u.found.try_iter() {
            if u.available.as_ref() != Some(&release) {
                // A newer release than the one being fetched or waiting.
                u.download = None;
                u.ready = None;
            }
            u.available = Some(release);
            u.auto_tried = false;
        }

        let mut failed = None;
        if let Some(rx) = &u.download {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                Ok(Ok(path)) => {
                    u.download = None;
                    u.ready = Some(path);
                }
                Ok(Err(e)) => {
                    u.download = None;
                    u.install_now = false;
                    failed = Some(e);
                }
                Err(TryRecvError::Disconnected) => {
                    u.download = None;
                    u.install_now = false;
                }
            }
        }
        if let Some(e) = failed {
            self.toast(self.tr.tf("err_update", &[("detail", &e)]));
        }

        let auto = self.settings.auto_update;
        let u = &mut self.updates;
        if let Some(release) = &u.available
            && u.download.is_none()
            && u.ready.is_none()
            && (u.install_now || (auto && !u.auto_tried))
        {
            u.auto_tried |= auto;
            let (tx, rx) = channel();
            let ctx = self.ctx.clone();
            let release = release.clone();
            std::thread::spawn(move || {
                let _ = tx.send(update::download(&release));
                ctx.request_repaint();
            });
            u.download = Some(rx);
        }

        if self.updates.ready.is_none() {
            return;
        }
        let mode = if self.updates.install_now {
            Install::Progress
        } else if auto && self.quiet_for_update() {
            Install::Silent {
                tray: self.hide_until.is_some()
                    || self.hwnd.is_some_and(|h| !platform::window::is_visible(h)),
            }
        } else {
            if auto {
                self.ctx.request_repaint_after(Duration::from_secs(30));
            }
            return;
        };
        let Some(installer) = self.updates.ready.take() else {
            return;
        };
        self.updates.install_now = false;
        match update::install(&installer, mode) {
            // The installer replaces this exe, then starts the new version.
            Ok(()) => self.quit(),
            Err(e) => self.toast(self.tr.tf("err_update", &[("detail", &e)])),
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
            && self.gate.task.is_none()
            && self.last_activity.elapsed() > IDLE_BEFORE_INSTALL
    }
}
