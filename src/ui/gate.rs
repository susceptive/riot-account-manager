use super::*;

impl App {
    pub(super) fn gate_screen(&mut self, ui: &mut Ui) {
        let creating = !self.vault_exists;
        let busy = self.gate.task.is_some();
        let estimate = if creating { 560.0 } else { 430.0 };
        ui.add_space(((ui.available_height() - estimate) / 2.0 - 30.0).max(0.0));

        centered_column(ui, GATE_W, |ui| {
            let tr = &self.tr;
            ui.vertical_centered(|ui| {
                hero_icon(ui, if creating { Icon::Shield } else { Icon::Lock }, ACCENT);
                ui.add_space(16.0);
                let title = if creating {
                    tr.t("setup_title")
                } else {
                    tr.t("unlock_title")
                };
                ui.label(RichText::new(title).font(bold(28.0)));
                let sub = if creating {
                    tr.t("setup_subtitle")
                } else {
                    tr.t("unlock_subtitle")
                };
                ui.label(RichText::new(sub).font(font(14.5)).color(palette().muted));
            });
            ui.add_space(20.0);

            let tips = (tr.t("show_password"), tr.t("hide_password"));
            field_label(ui, tr.t("master_password"));
            let reveal = self.settings.streamer_mode != Some(true);
            let r1 = password_field(ui, &mut self.gate.master, &mut self.gate.show, tips, reveal);
            if !busy
                && self.gate.master.is_empty()
                && self.gate.error.is_none()
                && !ui.ctx().memory(|m| m.focused().is_some())
            {
                r1.request_focus();
            }
            let mut submit = submitted(ui, &r1) && !creating;
            if creating {
                ui.add_space(2.0);
                field_label(ui, tr.t("master_password_repeat"));
                let r2 =
                    password_field(ui, &mut self.gate.repeat, &mut self.gate.show, tips, reveal);
                submit |= submitted(ui, &r2);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(tr.t("setup_hint"))
                            .font(font(13.0))
                            .color(palette().muted),
                    )
                });
                ui.add_space(4.0);
                let mut on = self.settings.streamer_mode == Some(true);
                if toggle_row(
                    ui,
                    Icon::Video,
                    tr.t("streamer_mode"),
                    tr.t("streamer_body"),
                    &mut on,
                ) {
                    self.settings.streamer_mode = Some(on);
                    self.settings.save();
                }
            }
            ui.add_space(4.0);
            toggle_row(
                ui,
                Icon::Key,
                tr.t("remember_me"),
                tr.t("remember_body"),
                &mut self.gate.remember,
            );
            if platform::input::caps_lock_on() {
                callout(ui, Icon::ArrowUp, tr.t("caps_lock"), WARNING);
            }
            if let Some(err) = &self.gate.error {
                callout(ui, Icon::Warning, err, theme::ERROR);
            }
            ui.add_space(8.0);

            let label = if busy {
                tr.t("please_wait")
            } else if creating {
                tr.t("setup_button")
            } else {
                tr.t("unlock_button")
            };
            ui.add_enabled_ui(!busy, |ui| {
                if primary_button(ui, label, ACCENT, ui.available_width(), 50.0).clicked() {
                    submit = true;
                }
            });
            ui.add_space(10.0);
            ui.vertical_centered(|ui| {
                if busy {
                    ui.add(egui::Spinner::new().size(22.0).color(ACCENT));
                } else if !creating
                    && link(ui, None, tr.t("forgot_link"), palette().muted).clicked()
                {
                    self.gate.confirm_reset = true;
                }
            });
            if submit && !busy {
                self.submit_gate(creating);
            }
        });

        if self.gate.confirm_reset {
            self.reset_dialog();
        }
        if self.gate.confirm_streamer {
            self.streamer_warning_dialog();
        }
    }

    /// Shown when creating the vault with streamer mode off.
    pub(super) fn streamer_warning_dialog(&mut self) {
        let tr = &self.tr;
        let (mut without, mut turn_on) = (false, false);
        Modal::new(Id::unique("streamer_warning"))
            .frame(modal_frame())
            .show(&self.ctx, |ui| {
                ui.set_width(MODAL_W);
                ui.vertical_centered(|ui| hero_icon(ui, Icon::Video, WARNING));
                ui.add_space(8.0);
                modal_header(
                    ui,
                    tr.t("streamer_off_title"),
                    Some(tr.t("streamer_off_body")),
                );
                ui.add_space(6.0);
                (without, turn_on) = button_pair(
                    ui,
                    tr.t("continue_without"),
                    tr.t("streamer_turn_on"),
                    ACCENT,
                );
            });
        if without || turn_on {
            self.set_streamer(turn_on);
            self.gate.confirm_streamer = false;
            self.gate.streamer_ack = true;
            self.submit_gate(true);
        }
    }

    /// One-time question for vaults created before streamer mode existed.
    pub(super) fn streamer_question_dialog(&mut self) {
        let tr = &self.tr;
        let (mut no, mut yes) = (false, false);
        Modal::new(Id::unique("streamer_question"))
            .frame(modal_frame())
            .show(&self.ctx, |ui| {
                ui.set_width(MODAL_W);
                ui.vertical_centered(|ui| hero_icon(ui, Icon::Video, ACCENT));
                ui.add_space(8.0);
                modal_header(ui, tr.t("streamer_question"), Some(tr.t("streamer_body")));
                ui.add_space(6.0);
                (no, yes) = button_pair(ui, tr.t("streamer_no"), tr.t("streamer_turn_on"), ACCENT);
            });
        if no || yes {
            self.set_streamer(yes);
        }
    }

    pub(super) fn submit_gate(&mut self, creating: bool) {
        let tr = &self.tr;
        if creating {
            if self.gate.master.chars().count() < MIN_MASTER_LEN {
                self.gate.error =
                    Some(tr.tf("err_too_short", &[("n", &MIN_MASTER_LEN.to_string())]));
                return;
            }
            if *self.gate.master != *self.gate.repeat {
                self.gate.error = Some(tr.t("err_mismatch").into());
                return;
            }
            if self.settings.streamer_mode != Some(true) && !self.gate.streamer_ack {
                self.gate.confirm_streamer = true;
                return;
            }
        } else if self.gate.master.is_empty() {
            return;
        }
        self.gate.error = None;
        let master = std::mem::take(&mut self.gate.master);
        self.gate.repeat.clear();
        let path = crate::paths::vault_file();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let result = if creating {
                Vault::create(&path, &master, KdfCost::default())
            } else {
                Vault::open(&path, &master)
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.gate.task = Some(rx);
    }

    pub(super) fn reset_dialog(&mut self) {
        let tr = &self.tr;
        let (mut cancel, mut reset) = (false, false);
        let r = Modal::new(Id::unique("reset"))
            .frame(modal_frame())
            .show(&self.ctx, |ui| {
                ui.set_width(MODAL_W);
                ui.vertical_centered(|ui| hero_icon(ui, Icon::Warning, theme::ERROR));
                ui.add_space(8.0);
                modal_header(ui, tr.t("reset_title"), Some(tr.t("reset_body")));
                ui.add_space(6.0);
                (cancel, reset) =
                    button_pair(ui, tr.t("cancel"), tr.t("reset_confirm"), theme::ERROR);
            });
        if reset {
            let _ = std::fs::remove_file(crate::paths::vault_file());
            remember::forget();
            self.lol.clear();
            self.clear_hotkeys();
            self.vault_exists = false;
            self.gate = Gate::default();
        } else if cancel || r.should_close() {
            self.gate.confirm_reset = false;
        }
    }
}
