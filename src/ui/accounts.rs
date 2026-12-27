use super::*;

impl App {
    pub(super) fn main_screen(&mut self, ui: &mut Ui) {
        let Some(vault) = &self.vault else { return };
        let count = vault.data.accounts.len();
        if count == 0 {
            if self.empty_state(ui) {
                self.open_editor(None);
            }
            return;
        }

        let (mut add, mut transfer) = (false, false);
        ui.horizontal(|ui| {
            ui.set_height(CONTROL_H);
            ui.label(RichText::new(self.tr.t("accounts_title")).font(bold(24.0)));
            count_pill(ui, count);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                add = button(
                    ui,
                    Some(Icon::Plus),
                    self.tr.t("add_account"),
                    Tone::Primary(GREEN),
                    0.0,
                    CONTROL_H,
                )
                .clicked();
                if count > 1 {
                    transfer =
                        icon_button(ui, Icon::Transfer, self.tr.t("transfer_title")).clicked();
                }
                if count > 3 {
                    search_field(ui, &mut self.search, self.tr.t("search_hint"), 240.0);
                }
            });
        });
        ui.add_space(14.0);
        self.update_banner(ui);
        if let Some(b) = self.busy() {
            callout(ui, Icon::Warning, &busy_text(&self.tr, b), WARNING);
            ui.add_space(10.0);
        }
        let blocked = self.play_block();

        let query = self.search.trim().to_lowercase();
        let vault = self.vault.as_ref().expect("checked above");
        let streamer = self.streamer();
        let status = status_fn(&self.tr, self.availability_snapshot());
        let visible: Vec<&Account> = vault
            .data
            .accounts
            .iter()
            .filter(|a| {
                query.is_empty()
                    || a.label.to_lowercase().contains(&query)
                    || a.username.to_lowercase().contains(&query)
            })
            .collect();

        let mut action = None;
        let max_h = ui.available_height() - 4.0;
        Frame::new()
            .fill(palette().surface)
            .stroke(Stroke::new(1.0, palette().border))
            .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
            .inner_margin(Margin::symmetric(0, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if visible.is_empty() {
                    ui.add_space(28.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(self.tr.t("no_results")).color(palette().muted))
                    });
                    ui.add_space(28.0);
                    return;
                }
                let player = self.player();
                egui::ScrollArea::vertical()
                    .max_height(max_h - 14.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (i, acc) in visible.iter().enumerate() {
                            let active = acc.puuid.is_some() && acc.puuid == player;
                            if let Some(a) = account_row(
                                ui,
                                &self.tr,
                                acc,
                                self.settings.hotkeys.get(&acc.id).map(String::as_str),
                                active,
                                i > 0,
                                streamer,
                                blocked.as_deref(),
                                &status,
                            ) {
                                action = Some(a);
                            }
                        }
                    });
            });
        drop(status);

        if add {
            self.open_editor(None);
        }
        if transfer {
            self.open_transfer();
        }
        match action {
            Some(RowAction::Play(id)) => self.start_launch(id),
            Some(RowAction::Edit(id)) => self.open_editor(Some(id)),
            Some(RowAction::SetGame(id, game)) => {
                if let Some(a) = self
                    .vault
                    .as_mut()
                    .and_then(|v| v.data.accounts.iter_mut().find(|a| a.id == id))
                {
                    a.game = game.to_owned();
                }
                self.persist();
            }
            None => {}
        }
    }

    pub(super) fn empty_state(&self, ui: &mut Ui) -> bool {
        ui.add_space(((ui.available_height() - 320.0) / 2.0 - 30.0).max(0.0));
        centered_column(ui, GATE_W, |ui| {
            ui.vertical_centered(|ui| {
                hero_icon(ui, Icon::Gamepad, ACCENT);
                ui.add_space(16.0);
                ui.label(RichText::new(self.tr.t("empty_title")).font(bold(26.0)));
                ui.label(
                    RichText::new(self.tr.t("empty_body"))
                        .font(font(14.5))
                        .color(palette().muted),
                );
                ui.add_space(20.0);
                button(
                    ui,
                    Some(Icon::Plus),
                    self.tr.t("add_account"),
                    Tone::Primary(GREEN),
                    260.0,
                    50.0,
                )
                .clicked()
            })
            .inner
        })
    }
}

fn count_pill(ui: &mut Ui, n: usize) {
    Frame::new()
        .fill(palette().surface_hi)
        .stroke(Stroke::new(1.0, palette().border))
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(
                RichText::new(n.to_string())
                    .font(bold(13.0))
                    .color(palette().muted),
            )
        });
}

/// Columns (avatar, name, game, Play, edit) sit on a fixed grid.
#[allow(clippy::too_many_arguments)]
fn account_row<'s>(
    ui: &mut Ui,
    tr: &I18n,
    acc: &Account,
    hotkey: Option<&str>,
    active: bool,
    divider: bool,
    streamer: bool,
    blocked: Option<&str>,
    status: &dyn Fn(&Game) -> Option<&'s str>,
) -> Option<RowAction> {
    let game = games::by_id(&acc.game);
    let color = rgb(game.color);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    let p = ui.painter().clone();
    if ui.rect_contains_pointer(rect) {
        p.rect_filled(
            rect.shrink2(vec2(8.0, 4.0)),
            CornerRadius::same(theme::RADIUS),
            palette().surface_hi.gamma_multiply(0.7),
        );
    }
    if divider {
        p.hline(
            (rect.left() + 24.0)..=(rect.right() - 24.0),
            rect.top(),
            Stroke::new(1.0, palette().border.gamma_multiply(0.8)),
        );
    }
    if active {
        let bar =
            Rect::from_center_size(pos2(rect.left() + 10.0, rect.center().y), vec2(3.0, 34.0));
        p.rect_filled(bar, CornerRadius::same(2), color);
    }

    let mut action = None;
    let mut row = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(vec2(24.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 12.0;

    match acc.avatar {
        Some(index) => {
            let (r, _) = row.allocate_exact_size(vec2(46.0, 46.0), Sense::hover());
            avatars::paint(row.painter(), index, r);
        }
        None => avatar(
            &mut row,
            &initial(&display_name(acc, streamer)),
            color,
            46.0,
        ),
    }
    if active {
        let dot = row.min_rect().right_bottom() + vec2(-5.0, -(ROW_H - 46.0) / 2.0 - 5.0);
        p.circle_filled(dot, 7.0, palette().surface);
        p.circle_filled(dot, 5.0, SUCCESS);
    }
    let controls_w = GAME_W + PLAY_W + CONTROL_H + 2.0 * 12.0;
    let name_w = (row.available_width() - controls_w - 12.0).max(80.0);
    row.allocate_ui_with_layout(vec2(name_w, 46.0), Layout::top_down(Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.add(
            egui::Label::new(RichText::new(display_name(acc, streamer)).font(bold(16.0)))
                .truncate(),
        );
        let user = if streamer {
            "••••••••"
        } else {
            acc.username.as_str()
        };
        let mut sub = user.to_owned();
        for extra in [active.then(|| tr.t("badge_active")), hotkey]
            .into_iter()
            .flatten()
        {
            sub.push_str("  ·  ");
            sub.push_str(extra);
        }
        ui.add(
            egui::Label::new(RichText::new(sub).font(font(13.0)).color(palette().muted)).truncate(),
        );
    });
    row.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if icon_button(ui, Icon::Edit, tr.t("edit")).clicked() {
            action = Some(RowAction::Edit(acc.id));
        }
        let play = ui
            .add_enabled_ui(blocked.is_none(), |ui| {
                button(
                    ui,
                    Some(Icon::Play),
                    tr.t("play"),
                    Tone::Primary(color),
                    PLAY_W,
                    CONTROL_H,
                )
            })
            .inner;
        let play = match blocked {
            Some(why) => play.on_disabled_hover_text(why),
            None => play.on_hover_text(game.name),
        };
        if play.clicked() {
            action = Some(RowAction::Play(acc.id));
        }
        if let Some(g) = game_picker(ui, ("row_game", acc.id), game, GAME_W, status) {
            action = Some(RowAction::SetGame(acc.id, g));
        }
    });
    action
}
