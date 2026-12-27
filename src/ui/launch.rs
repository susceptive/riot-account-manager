use super::*;

impl App {
    pub(super) fn start_launch(&mut self, id: u64) {
        let accounts = self.vault.iter().flat_map(|v| &v.data.accounts);
        if let Some(game) = accounts.filter(|a| a.id == id).map(|a| &a.game).next() {
            self.start_launch_of(id, games::by_id(game));
        }
    }

    pub(super) fn start_launch_of(&mut self, id: u64, game: &'static Game) {
        let Some(acc) = self
            .vault
            .as_ref()
            .and_then(|v| v.data.accounts.iter().find(|a| a.id == id))
        else {
            return;
        };
        // Switching restarts Riot Client, which would abandon the queue or match.
        if let Some(b) = self.busy() {
            self.toast(busy_text(&self.tr, b));
            return;
        }
        // Ask before closing anything; a run that only finds out after sign-in asks then.
        let missing =
            self.availability_snapshot().get(game.id) == Some(&Availability::NotInstalled);
        self.launch = Some(LaunchView {
            account_id: id,
            account_name: display_name(acc, self.streamer()),
            game,
            rx: None,
            state: LaunchState::ConfirmInstall(None),
        });
        if !missing {
            self.run_launch(false);
        }
    }

    /// Starts the worker for the open launch dialog; `install` when the user
    /// already agreed to install the game.
    fn run_launch(&mut self, install: bool) {
        let Some(view) = &mut self.launch else { return };
        let Some(acc) = self
            .vault
            .as_ref()
            .and_then(|v| v.data.accounts.iter().find(|a| a.id == view.account_id))
        else {
            self.launch = None;
            return;
        };
        match launcher::resolve_client(self.settings.riot_client_path.as_deref()) {
            Some(client) => {
                let req = launcher::Request {
                    client,
                    username: Zeroizing::new(acc.username.clone()),
                    password: Zeroizing::new(acc.password.clone()),
                    game: view.game,
                    install,
                };
                let ctx = self.ctx.clone();
                view.rx = Some(launcher::spawn(req, move || ctx.request_repaint()));
                view.state = LaunchState::Running(Step::Close);
            }
            None => view.state = LaunchState::Failed(LaunchError::ClientNotFound),
        }
    }

    pub(super) fn launch_dialog(&mut self) {
        let Some(view) = &self.launch else { return };
        let tr = &self.tr;
        let color = rgb(view.game.color);
        let (mut close, mut restart, mut install, mut retry) = (false, false, false, false);
        Modal::new(Id::unique("launch"))
            .frame(modal_frame())
            .show(&self.ctx, |ui| {
                ui.set_width(MODAL_W);
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
                    ui.painter()
                        .circle_filled(rect.center(), 36.0, color.gamma_multiply(0.12));
                    ui.painter().circle_stroke(
                        rect.center(),
                        35.5,
                        Stroke::new(1.0, color.gamma_multiply(0.5)),
                    );
                    paint_game_icon(
                        ui,
                        view.game,
                        Rect::from_center_size(rect.center(), vec2(44.0, 44.0)),
                        true,
                    );
                    ui.add_space(8.0);
                    ui.label(RichText::new(view.game.name).font(bold(22.0)).color(color));
                    ui.label(
                        RichText::new(tr.tf("launch_account", &[("name", &view.account_name)]))
                            .color(palette().muted),
                    );
                });
                ui.add_space(14.0);

                let current = match &view.state {
                    LaunchState::Running(s) => Some(*s),
                    LaunchState::Updating { .. }
                    | LaunchState::Installing { .. }
                    | LaunchState::ConfirmInstall(Some(_)) => Some(Step::Game),
                    _ => None,
                };
                let failed = matches!(view.state, LaunchState::Failed(_));
                // Nothing has run yet while the launch waits for the install answer.
                let started = !matches!(view.state, LaunchState::ConfirmInstall(None));
                if started {
                    Frame::new()
                        .fill(palette().field)
                        .stroke(Stroke::new(1.0, palette().border))
                        .corner_radius(CornerRadius::same(theme::RADIUS))
                        .inner_margin(Margin::symmetric(18, 14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for step in Step::ALL {
                                ui.horizontal(|ui| {
                                    let (done, text_color) = match current {
                                        Some(c) if step < c => (true, palette().text),
                                        Some(c) if step == c => (false, palette().text),
                                        Some(_) => (false, palette().muted),
                                        None => (
                                            !failed,
                                            if failed {
                                                palette().muted
                                            } else {
                                                palette().text
                                            },
                                        ),
                                    };
                                    let (rect, _) =
                                        ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                                    let p = ui.painter();
                                    if current == Some(step) {
                                        egui::Spinner::new()
                                            .size(18.0)
                                            .color(color)
                                            .paint_at(ui, rect);
                                    } else if done {
                                        p.circle_filled(
                                            rect.center(),
                                            10.0,
                                            SUCCESS.gamma_multiply(0.18),
                                        );
                                        icons::paint(p, Icon::Check, rect.shrink(6.0), SUCCESS);
                                    } else {
                                        p.circle_stroke(
                                            rect.center(),
                                            9.0,
                                            Stroke::new(1.5, palette().border),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(tr.t(step.key()))
                                            .font(font(15.0))
                                            .color(text_color),
                                    );
                                });
                            }
                        });
                    ui.add_space(10.0);
                }
                let game = [("game", view.game.name)];
                match &view.state {
                    LaunchState::ConfirmInstall(_) => {
                        callout(
                            ui,
                            Icon::Download,
                            &tr.tf("launch_install_confirm", &game),
                            ACCENT,
                        );
                        ui.add_space(6.0);
                        (close, install) = button_pair_icon(
                            ui,
                            tr.t("cancel"),
                            Icon::Download,
                            tr.t("launch_install"),
                            ACCENT,
                        );
                    }
                    LaunchState::Running(_) => callout(ui, Icon::Info, tr.t("hands_off"), WARNING),
                    LaunchState::Updating { manual } | LaunchState::Installing { manual } => {
                        let installing = matches!(view.state, LaunchState::Installing { .. });
                        if *manual {
                            let key = if installing {
                                "launch_install_manual"
                            } else {
                                "launch_update_manual"
                            };
                            callout(ui, Icon::Warning, &tr.tf(key, &game), WARNING);
                        } else if installing {
                            callout(ui, Icon::Info, &tr.tf("launch_installing", &game), WARNING);
                        } else {
                            callout(ui, Icon::Info, tr.t("launch_updating"), WARNING);
                        }
                        ui.add_space(6.0);
                        // Closing only hides the dialog; the game still starts once patched.
                        close =
                            secondary_button(ui, tr.t("close"), ui.available_width(), CONTROL_H)
                                .clicked();
                    }
                    LaunchState::Done(_) => {
                        callout(ui, Icon::Check, tr.t("launch_done"), SUCCESS);
                        ui.add_space(6.0);
                        close =
                            secondary_button(ui, tr.t("close"), ui.available_width(), CONTROL_H)
                                .clicked();
                    }
                    LaunchState::Failed(e) => {
                        callout(ui, Icon::Warning, &launch_error(tr, e), theme::ERROR);
                        ui.add_space(6.0);
                        match e {
                            LaunchError::NeedsAdmin => {
                                (close, restart) = button_pair_icon(
                                    ui,
                                    tr.t("close"),
                                    Icon::Shield,
                                    tr.t("restart_admin"),
                                    ACCENT,
                                );
                            }
                            // Fails the same way until the path is set in Settings.
                            LaunchError::ClientNotFound => {
                                close = secondary_button(
                                    ui,
                                    tr.t("close"),
                                    ui.available_width(),
                                    CONTROL_H,
                                )
                                .clicked();
                            }
                            _ => {
                                (close, retry) = button_pair_icon(
                                    ui,
                                    tr.t("close"),
                                    Icon::Play,
                                    tr.t("retry"),
                                    ACCENT,
                                );
                            }
                        }
                    }
                }
            });
        if install {
            let Some(view) = &mut self.launch else { return };
            let installing = LaunchState::Installing { manual: false };
            match std::mem::replace(&mut view.state, installing) {
                LaunchState::ConfirmInstall(Some(reply)) => {
                    // A run gone in the meantime is already over; nothing to answer.
                    let _ = reply.send(true);
                }
                _ => self.run_launch(true),
            }
            return;
        }
        if retry {
            let (id, game) = (view.account_id, view.game);
            self.start_launch_of(id, game);
            return;
        }
        if restart {
            let id = view.account_id;
            if platform::elevation::relaunch_elevated(&format!("--launch {id}")) {
                self.quitting.store(true, Ordering::SeqCst);
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if close {
            self.launch = None;
        }
    }
}
