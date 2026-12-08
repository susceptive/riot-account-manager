use super::*;

impl App {
    pub(super) fn page(&mut self, ui: &mut Ui) {
        Frame::new()
            .inner_margin(Margin::symmetric(32, 22))
            .show(ui, |ui| {
                centered_column(ui, CONTENT_W, |ui| {
                    self.top_bar(ui);
                    if self.vault.is_some() {
                        self.main_screen(ui);
                    } else {
                        self.gate_screen(ui);
                    }
                });
            });
    }

    pub(super) fn top_bar(&mut self, ui: &mut Ui) {
        let unlocked = self.vault.is_some();
        ui.horizontal(|ui| {
            ui.set_height(CONTROL_H);
            logo(ui, &self.logo, 34.0);
            ui.add_space(2.0);
            ui.label(RichText::new(self.tr.t("app_title")).font(bold(18.0)));
            // right to left: settings, lock, language, theme
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if unlocked {
                    if icon_button(ui, Icon::Gear, self.tr.t("settings")).clicked() {
                        self.settings_open = true;
                        self.client_path_edit =
                            self.settings.riot_client_path.clone().unwrap_or_default();
                    }
                    if icon_button(ui, Icon::Lock, self.tr.t("lock")).clicked() {
                        self.lock();
                        return;
                    }
                }
                let auto = self.settings.language.is_none();
                if let Some(choice) = language_picker(ui, &self.tr, auto, 230.0) {
                    self.set_language(choice);
                }
                let mut light = self.settings.light_theme;
                if theme_switch(ui, &mut light, self.tr.t("theme")) {
                    self.set_light_theme(light);
                }
            });
        });
        ui.add_space(14.0);
        let r = ui.available_rect_before_wrap();
        ui.painter()
            .hline(r.x_range(), r.top(), Stroke::new(1.0, palette().border));
        ui.add_space(22.0);
    }

    /// Full exit, tray icon included, as opposed to hiding to the tray.
    pub(super) fn quit(&mut self) {
        self.quitting.store(true, Ordering::SeqCst);
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// Stay in the tray or quit, asked after the window's close button.
    pub(super) fn close_dialog(&mut self) {
        let Some(mut dont_ask) = self.close_prompt else {
            return;
        };
        let tr = &self.tr;
        let (mut quit, mut to_tray) = (false, false);
        let r = Modal::new(Id::unique("close"))
            .frame(modal_frame())
            .show(&self.ctx, |ui| {
                ui.set_width(MODAL_W);
                ui.vertical_centered(|ui| hero_icon(ui, Icon::Power, ACCENT));
                ui.add_space(8.0);
                modal_header(ui, tr.t("close_title"), Some(tr.t("close_body")));
                toggle_row(
                    ui,
                    Icon::Check,
                    tr.t("dont_ask_again"),
                    tr.t("dont_ask_again_body"),
                    &mut dont_ask,
                );
                ui.add_space(8.0);
                (quit, to_tray) = button_pair_icon(
                    ui,
                    tr.t("quit_app"),
                    Icon::Tray,
                    tr.t("stay_in_tray"),
                    ACCENT,
                );
            });
        if quit || to_tray {
            if dont_ask {
                self.settings.ask_on_close = false;
                self.settings.close_to_tray = to_tray;
                self.settings.save();
            }
            self.close_prompt = None;
            if quit {
                self.quit();
            } else {
                self.ctx
                    .send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        } else if r.should_close() {
            self.close_prompt = None;
        } else {
            self.close_prompt = Some(dont_ask);
        }
    }

    pub(super) fn toast_overlay(&mut self) {
        let Some((msg, at)) = &self.toast else { return };
        if at.elapsed() > Duration::from_secs(5) {
            self.toast = None;
            return;
        }
        egui::Area::new(Id::unique("toast"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
            .show(&self.ctx, |ui| {
                Frame::new()
                    .fill(palette().surface_hi)
                    .stroke(Stroke::new(1.0, theme::ERROR))
                    .corner_radius(CornerRadius::same(theme::RADIUS))
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| ui.label(RichText::new(msg).color(palette().text)));
            });
        self.ctx.request_repaint_after(Duration::from_millis(500));
    }
}
