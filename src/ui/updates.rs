use std::sync::mpsc::channel;

use super::*;
use crate::update::{self, Release};

/// Looked up again after this long, for apps left running in the tray.
const RECHECK: Duration = Duration::from_secs(6 * 60 * 60);

pub(super) struct Updates {
    available: Arc<Mutex<Option<Release>>>,
    installing: Option<Receiver<Result<(), String>>>,
}

impl Updates {
    pub(super) fn start(ctx: &egui::Context) -> Self {
        let available = Arc::new(Mutex::new(None));
        let shared = available.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            loop {
                if let Some(release) = update::available() {
                    *shared.lock().unwrap_or_else(|e| e.into_inner()) = Some(release);
                    ctx.request_repaint();
                }
                std::thread::sleep(RECHECK);
            }
        });
        Self {
            available,
            installing: None,
        }
    }
}

impl App {
    pub(super) fn update_banner(&mut self, ui: &mut Ui) {
        let Some(release) = self
            .updates
            .available
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        else {
            return;
        };
        let installing = self.updates.installing.is_some();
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
                    let text = self
                        .tr
                        .tf("update_available", &[("version", &release.version)]);
                    ui.label(RichText::new(text).font(font(14.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if installing {
                            ui.label(
                                RichText::new(self.tr.t("update_downloading"))
                                    .font(font(14.0))
                                    .color(palette().muted),
                            );
                        } else {
                            start = primary_button(ui, self.tr.t("update_now"), ACCENT, 0.0, 36.0)
                                .clicked();
                        }
                    });
                });
            });
        ui.add_space(10.0);
        if start {
            let (tx, rx) = channel();
            let ctx = self.ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(update::install(&release));
                ctx.request_repaint();
            });
            self.updates.installing = Some(rx);
        }
    }

    pub(super) fn poll_update(&mut self) {
        let Some(rx) = &self.updates.installing else {
            return;
        };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => {}
            // The installer is running and will start the new version.
            Ok(Ok(())) => self.quit(),
            Ok(Err(e)) => {
                self.updates.installing = None;
                self.toast(self.tr.tf("err_update", &[("detail", &e)]));
            }
            Err(TryRecvError::Disconnected) => self.updates.installing = None,
        }
    }
}
