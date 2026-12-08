use std::path::PathBuf;
use std::sync::mpsc::channel;

use super::*;
use crate::backup::{self, BackupError};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BackupKind {
    Export,
    Import,
}

pub(super) struct BackupView {
    kind: BackupKind,
    path: PathBuf,
    password: Zeroizing<String>,
    repeat: Zeroizing<String>,
    show: bool,
    error: Option<String>,
    /// The accounts written (export) or read (import).
    task: Option<Receiver<Result<Vec<Account>, BackupError>>>,
}

fn file_dialog(tr: &I18n) -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter(tr.t("backup_file_type"), &[backup::EXTENSION])
}

fn backup_error(tr: &I18n, e: &BackupError) -> String {
    match e {
        BackupError::WrongPassword => tr.t("err_wrong_password").into(),
        BackupError::NotABackup => tr.t("err_not_backup").into(),
        BackupError::Io(io) => tr.tf("err_vault_io", &[("detail", &io.to_string())]),
    }
}

impl App {
    pub(super) fn start_backup(&mut self, kind: BackupKind) {
        let dialog = file_dialog(&self.tr);
        let path = match kind {
            BackupKind::Export => dialog
                .set_file_name(format!("riot-accounts.{}", backup::EXTENSION))
                .save_file(),
            BackupKind::Import => dialog.pick_file(),
        };
        let Some(path) = path else { return };
        self.backup = Some(BackupView {
            kind,
            path,
            password: Zeroizing::default(),
            repeat: Zeroizing::default(),
            show: false,
            error: None,
            task: None,
        });
    }

    fn run_backup(&mut self) {
        let Some(view) = &mut self.backup else { return };
        let password = view.password.clone();
        let path = view.path.clone();
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        match view.kind {
            BackupKind::Export => {
                let accounts = self
                    .vault
                    .as_ref()
                    .map(|v| v.data.accounts.clone())
                    .unwrap_or_default();
                std::thread::spawn(move || {
                    let _ = tx.send(backup::export(&path, &accounts, &password).map(|()| accounts));
                    ctx.request_repaint();
                });
            }
            BackupKind::Import => {
                std::thread::spawn(move || {
                    let _ = tx.send(backup::import(&path, &password));
                    ctx.request_repaint();
                });
            }
        }
        view.error = None;
        view.task = Some(rx);
    }

    pub(super) fn poll_backup(&mut self) {
        let Some(view) = &mut self.backup else { return };
        let Some(rx) = &view.task else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(BackupError::NotABackup),
        };
        view.task = None;
        match (view.kind, result) {
            (_, Err(e)) => view.error = Some(backup_error(&self.tr, &e)),
            (BackupKind::Export, Ok(accounts)) => {
                self.backup = None;
                self.toast(
                    self.tr
                        .tf("export_done", &[("count", &accounts.len().to_string())]),
                );
            }
            (BackupKind::Import, Ok(accounts)) => {
                self.backup = None;
                let total = accounts.len();
                let added = self.vault.as_mut().map_or(0, |v| v.merge(accounts));
                if added > 0 {
                    self.persist();
                }
                let skipped = total - added;
                self.toast(self.tr.tf(
                    "import_done",
                    &[
                        ("added", &added.to_string()),
                        ("skipped", &skipped.to_string()),
                    ],
                ));
            }
        }
    }

    pub(super) fn backup_dialog(&mut self) {
        let Some(view) = &mut self.backup else { return };
        let tr = &self.tr;
        let exporting = view.kind == BackupKind::Export;
        let busy = view.task.is_some();
        let mut submit = false;
        let mut cancel = false;
        let reveal = self.settings.streamer_mode != Some(true);
        let r = Modal::new(Id::unique("backup"))
            .frame(modal_frame())
            .show(&self.ctx, |ui| {
                ui.set_width(MODAL_W);
                let (icon, title, body) = if exporting {
                    (Icon::Upload, tr.t("export_title"), tr.t("export_body"))
                } else {
                    (Icon::Download, tr.t("import_title"), tr.t("import_body"))
                };
                ui.vertical_centered(|ui| hero_icon(ui, icon, ACCENT));
                ui.add_space(8.0);
                modal_header(ui, title, Some(body));
                ui.label(
                    RichText::new(view.path.display().to_string())
                        .font(font(12.5))
                        .color(palette().muted),
                );
                ui.add_space(8.0);
                let tips = (tr.t("show_password"), tr.t("hide_password"));
                field_label(ui, tr.t("backup_password"));
                let r1 = password_field(ui, &mut view.password, &mut view.show, tips, reveal);
                if view.password.is_empty() && !busy {
                    r1.request_focus();
                }
                let mut entered = submitted(ui, &r1);
                if exporting {
                    field_label(ui, tr.t("master_password_repeat"));
                    let r2 = password_field(ui, &mut view.repeat, &mut view.show, tips, reveal);
                    entered = submitted(ui, &r2);
                }
                if let Some(e) = &view.error {
                    ui.add_space(6.0);
                    callout(ui, Icon::Warning, e, theme::ERROR);
                }
                ui.add_space(12.0);
                let action = if exporting {
                    tr.t("export_btn")
                } else {
                    tr.t("import_btn")
                };
                ui.add_enabled_ui(!busy, |ui| {
                    let (c, s) = button_pair_icon(ui, tr.t("cancel"), icon, action, ACCENT);
                    cancel = c;
                    submit = s || entered;
                });
            });
        if busy {
            return;
        }
        if cancel || r.should_close() {
            self.backup = None;
            return;
        }
        if !submit {
            return;
        }
        let error = if view.password.chars().count() < MIN_MASTER_LEN {
            Some(tr.tf("err_too_short", &[("n", &MIN_MASTER_LEN.to_string())]))
        } else if exporting && *view.password != *view.repeat {
            Some(tr.t("err_mismatch").to_owned())
        } else {
            None
        };
        match error {
            Some(e) => view.error = Some(e),
            None => self.run_backup(),
        }
    }
}
