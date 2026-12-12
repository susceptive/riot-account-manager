use super::backup_dialog::BackupKind;
use super::*;

impl App {
    pub(super) fn settings_dialog(&mut self) {
        if !self.settings_open {
            return;
        }
        let mut close = false;
        let mut new_lang = None;
        let mut path_changed = false;
        let mut detect = false;
        let mut new_lock = None;
        let mut streamer_changed = None;
        let mut autostart_changed = None;
        let mut tray_changed = None;
        let mut ask_changed = None;
        let mut auto_update_changed = None;
        let mut theme_changed = None;
        let mut remember_changed = None;
        let mut backup = None;
        let resolved = launcher::resolve_client(self.settings.riot_client_path.as_deref());
        let r = Modal::new(Id::unique("settings"))
            .frame(modal_frame())
            .show(&self.ctx, |ui| {
                let tr = &self.tr;
                ui.set_width(MODAL_W + 60.0);
                let header_top = ui.cursor().top();
                modal_header(ui, tr.t("settings"), None);
                // Painted in the header's corner so it takes no room of its own.
                ui.painter().text(
                    pos2(ui.max_rect().right(), header_top + 13.0),
                    Align2::RIGHT_CENTER,
                    concat!("v", env!("CARGO_PKG_VERSION")),
                    font(12.5),
                    palette().muted,
                );
                fit_scroll(ui, 230.0, |ui| {
                    let full = ui.available_width();

                    field_label(ui, tr.t("language"));
                    new_lang = language_picker(ui, tr, self.settings.language.is_none(), full);

                    ui.add_space(6.0);
                    field_label(ui, tr.t("theme"));
                    ui.horizontal(|ui| {
                        let mut light = self.settings.light_theme;
                        if theme_switch(ui, &mut light, tr.t("theme")) {
                            theme_changed = Some(light);
                        }
                        ui.add_space(4.0);
                        let name = if light { "theme_light" } else { "theme_dark" };
                        ui.label(RichText::new(tr.t(name)).font(font(15.0)));
                    });

                    ui.add_space(6.0);
                    field_label(ui, tr.t("riot_client_path"));
                    let hint = resolved
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    path_changed =
                        text_field(ui, &mut self.client_path_edit, &hint, full, false).changed();
                    ui.horizontal(|ui| {
                        ui.set_height(36.0);
                        let (icon, text, color) = match &resolved {
                            Some(_) => (Icon::Check, tr.t("path_ok"), SUCCESS),
                            None => (Icon::Warning, tr.t("path_missing"), theme::ERROR),
                        };
                        let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                        icons::paint(ui.painter(), icon, ir, color);
                        ui.label(RichText::new(text).font(font(13.5)).color(color));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            detect = secondary_button(ui, tr.t("auto_detect"), 0.0, 36.0).clicked();
                        });
                    });

                    ui.add_space(6.0);
                    let mut on = self.settings.streamer_mode == Some(true);
                    streamer_changed = toggle_row(
                        ui,
                        Icon::Video,
                        tr.t("streamer_mode"),
                        tr.t("streamer_body"),
                        &mut on,
                    )
                    .then_some(on);

                    ui.add_space(6.0);
                    let remembered = remember::is_enabled();
                    let mut on = remembered;
                    remember_changed = toggle_row(
                        ui,
                        Icon::Key,
                        tr.t("remember_me"),
                        tr.t("remember_body"),
                        &mut on,
                    )
                    .then_some(on);

                    ui.add_space(6.0);
                    let mut on = self.autostart;
                    autostart_changed = toggle_row(
                        ui,
                        Icon::Power,
                        tr.t("start_with_windows"),
                        tr.t("start_with_windows_body"),
                        &mut on,
                    )
                    .then_some(on);
                    ui.add_space(6.0);
                    let mut on = self.settings.close_to_tray;
                    tray_changed = toggle_row(
                        ui,
                        Icon::Tray,
                        tr.t("close_to_tray"),
                        tr.t("close_to_tray_body"),
                        &mut on,
                    )
                    .then_some(on);
                    ui.add_space(6.0);
                    let mut on = self.settings.ask_on_close;
                    ask_changed = toggle_row(
                        ui,
                        Icon::Info,
                        tr.t("ask_on_close"),
                        tr.t("ask_on_close_body"),
                        &mut on,
                    )
                    .then_some(on);
                    ui.add_space(6.0);
                    let mut on = self.settings.auto_update;
                    auto_update_changed = toggle_row(
                        ui,
                        Icon::Download,
                        tr.t("auto_update"),
                        tr.t("auto_update_body"),
                        &mut on,
                    )
                    .then_some(on);

                    ui.add_space(6.0);
                    field_label(ui, tr.t("auto_lock"));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                        for m in AUTO_LOCK_CHOICES {
                            let text = if m == 0 {
                                tr.t("never").to_owned()
                            } else {
                                tr.tf("minutes", &[("n", &m.to_string())])
                            };
                            let selected = self.settings.auto_lock_minutes == m;
                            if ui
                                .add_enabled_ui(m == 0 || !remembered, |ui| {
                                    chip(ui, &text, selected, ACCENT)
                                })
                                .inner
                                .clicked()
                            {
                                new_lock = Some(m);
                            }
                        }
                    });
                    if remembered {
                        let hint = tr.tf(
                            "auto_lock_remember_hint",
                            &[("setting", tr.t("remember_me"))],
                        );
                        ui.label(RichText::new(hint).font(font(13.0)).color(palette().muted));
                    }

                    ui.add_space(6.0);
                    field_label(ui, tr.t("backup_title"));
                    ui.horizontal(|ui| {
                        let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                        for (icon, key, kind) in [
                            (Icon::Upload, "export_btn", BackupKind::Export),
                            (Icon::Download, "import_btn", BackupKind::Import),
                        ] {
                            if button(ui, Some(icon), tr.t(key), Tone::Secondary, half, CONTROL_H)
                                .clicked()
                            {
                                backup = Some(kind);
                            }
                        }
                    });

                    ui.add_space(10.0);
                    Frame::new()
                        .fill(palette().field)
                        .stroke(Stroke::new(1.0, palette().border))
                        .corner_radius(CornerRadius::same(theme::RADIUS))
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let (ir, _) =
                                    ui.allocate_exact_size(vec2(17.0, 17.0), Sense::hover());
                                icons::paint(ui.painter(), Icon::Shield, ir, ACCENT);
                                ui.label(RichText::new(tr.t("security_title")).font(bold(15.0)));
                            });
                            ui.label(
                                RichText::new(tr.t("security_body"))
                                    .font(font(13.5))
                                    .color(palette().muted),
                            );
                        });
                });
                close = primary_button(ui, tr.t("close"), ACCENT, ui.available_width(), CONTROL_H)
                    .clicked();
            });

        if let Some(code) = new_lang {
            self.set_language(code);
        }
        if path_changed {
            let p = self.client_path_edit.trim().trim_matches('"');
            self.settings.riot_client_path = (!p.is_empty()).then(|| p.to_owned());
            self.settings.save();
        }
        // A failed search keeps the path the user set.
        if detect {
            match launcher::detect_client() {
                Some(p) => {
                    self.settings.riot_client_path = None;
                    self.client_path_edit = p.display().to_string();
                    self.settings.save();
                }
                None => {
                    let msg = self.tr.t("err_client_not_found").to_owned();
                    self.toast(msg);
                }
            }
        }
        if let Some(on) = autostart_changed {
            if let Err(e) = platform::autostart::set_enabled(on) {
                let msg = self.tr.tf("err_launch_other", &[("detail", &e)]);
                self.toast(msg);
            }
            self.autostart = platform::autostart::is_enabled();
        }
        if let Some(light) = theme_changed {
            self.set_light_theme(light);
        }
        if let Some(on) = tray_changed {
            self.settings.close_to_tray = on;
            self.settings.save();
        }
        if let Some(on) = ask_changed {
            self.settings.ask_on_close = on;
            self.settings.save();
        }
        if let Some(on) = auto_update_changed {
            self.settings.auto_update = on;
            self.settings.save();
        }
        if let Some(on) = remember_changed {
            if on {
                match self.vault.as_ref().map(|v| remember::save(v.key())) {
                    Some(Ok(())) => self.never_auto_lock(),
                    Some(Err(e)) => {
                        self.toast(self.tr.tf("err_vault_io", &[("detail", &e.to_string())]))
                    }
                    None => {}
                }
            } else {
                remember::forget();
            }
        }
        if let Some(on) = streamer_changed {
            self.set_streamer(on);
        }
        if let Some(kind) = backup {
            self.start_backup(kind);
        }
        if let Some(m) = new_lock {
            self.settings.auto_lock_minutes = m;
            self.settings.save();
        }
        if close || r.should_close() {
            self.settings_open = false;
        }
    }

    /// Remember-me trusts this Windows account with the vault, so it stays
    /// open: auto-lock is held at Never while remember-me is on.
    pub(super) fn never_auto_lock(&mut self) {
        if self.settings.auto_lock_minutes != 0 {
            self.settings.auto_lock_minutes = 0;
            self.settings.save();
        }
    }
}
