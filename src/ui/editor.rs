use super::*;

fn avatar_button(ui: &mut Ui, tr: &I18n, current: u16) -> bool {
    const SIDE: f32 = 92.0;
    let (rect, r) = ui.allocate_exact_size(vec2(SIDE, SIDE), Sense::click());
    let p = ui.painter();
    avatars::paint(p, current, rect);
    if r.hovered() {
        p.rect_stroke(
            rect.expand(3.0),
            CornerRadius::same((SIDE * 0.24 + 3.0) as u8),
            Stroke::new(2.5, ACCENT),
            egui::StrokeKind::Middle,
        );
    }
    // pencil badge so it's clear the picture can be changed
    let badge =
        egui::Rect::from_center_size(rect.right_bottom() - vec2(6.0, 6.0), vec2(30.0, 30.0));
    p.circle_filled(badge.center(), 15.0, palette().surface);
    p.circle_filled(badge.center(), 12.5, ACCENT);
    icons::paint(p, Icon::Edit, badge.shrink(8.5), Color32::WHITE);
    r.on_hover_text(tr.t("choose_avatar"))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn avatar_grid(ui: &mut Ui, current: u16) -> Option<u16> {
    const COLS: usize = 6;
    const CELL: f32 = 56.0;
    const GAP: f32 = 12.0;
    let grid_w = COLS as f32 * CELL + (COLS - 1) as f32 * GAP;
    let rows = usize::from(avatars::COUNT).div_ceil(COLS);
    let (area, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), rows as f32 * (CELL + GAP) - GAP),
        Sense::hover(),
    );
    let left = area.left() + ((area.width() - grid_w) / 2.0).max(0.0);
    let mut picked = None;
    for i in 0..avatars::COUNT {
        let (col, row) = (usize::from(i) % COLS, usize::from(i) / COLS);
        let min = pos2(
            left + col as f32 * (CELL + GAP),
            area.top() + row as f32 * (CELL + GAP),
        );
        let cell = Rect::from_min_size(min, vec2(CELL, CELL));
        let r = ui.interact(cell, ui.scope_id().with(("avatar", i)), Sense::click());
        let selected = current == i;
        let p = ui.painter();
        avatars::paint(p, i, if r.hovered() { cell.expand(3.0) } else { cell });
        if selected || r.hovered() {
            let color = if selected {
                ACCENT
            } else {
                palette().border_strong
            };
            p.rect_stroke(
                cell.expand(4.0),
                CornerRadius::same((CELL * 0.24 + 4.0) as u8),
                Stroke::new(2.5, color),
                egui::StrokeKind::Middle,
            );
        }
        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            picked = Some(i);
        }
    }
    picked
}

impl App {
    pub(super) fn open_editor(&mut self, id: Option<u64>) {
        let existing = id.and_then(|id| {
            self.vault
                .as_ref()?
                .data
                .accounts
                .iter()
                .find(|a| a.id == id)
        });
        self.editor = Some(match existing {
            Some(a) => Editor {
                id: Some(a.id),
                label: a.label.clone(),
                username: Zeroizing::new(a.username.clone()),
                password: Zeroizing::new(a.password.clone()),
                game: games::by_id(&a.game).id,
                avatar: a.avatar.unwrap_or_else(avatars::random),
                picking_avatar: false,
                show_password: false,
                error: None,
                hotkey: self.hotkey_of(a.id),
                capturing: false,
            },
            None => Editor {
                id: None,
                label: String::new(),
                username: Zeroizing::default(),
                password: Zeroizing::default(),
                game: games::GAMES[0].id,
                avatar: avatars::random(),
                picking_avatar: false,
                show_password: false,
                error: None,
                hotkey: None,
                capturing: false,
            },
        });
    }

    pub(super) fn avatar_dialog(&mut self) {
        let Some(ed) = self.editor.as_mut().filter(|e| e.picking_avatar) else {
            return;
        };
        let tr = &self.tr;
        let mut close = false;
        let r = Modal::new(Id::unique("avatars"))
            .frame(modal_frame())
            .show(&self.ctx, |ui| {
                ui.set_width(MODAL_W);
                modal_header(ui, tr.t("choose_avatar"), None);
                if let Some(i) = avatar_grid(ui, ed.avatar) {
                    ed.avatar = i;
                    close = true;
                }
                ui.add_space(16.0);
                let (cancel, shuffle) = button_pair_icon(
                    ui,
                    tr.t("cancel"),
                    Icon::Shuffle,
                    tr.t("random_avatar"),
                    ACCENT,
                );
                if shuffle {
                    ed.avatar = avatars::random_other(ed.avatar);
                }
                close |= cancel || shuffle;
            });
        if close || r.should_close() {
            ed.picking_avatar = false;
        }
    }

    pub(super) fn editor_dialog(&mut self) {
        let streamer = self.streamer();
        let snapshot = self.availability_snapshot();
        let Some(ed) = &mut self.editor else { return };
        let status = status_fn(&self.tr, snapshot);
        let tr = &self.tr;
        let mut action = EditorAction::None;
        let r = Modal::new(Id::unique("editor"))
            .frame(modal_frame())
            .show(&self.ctx, |ui| {
                ui.set_width(MODAL_W);
                let title = if ed.id.is_some() {
                    tr.t("edit_account")
                } else {
                    tr.t("add_account")
                };
                modal_header(ui, title, None);

                let (r_label, r_user, r_pass) = fit_scroll(ui, 280.0, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(4.0);
                        if avatar_button(ui, tr, ed.avatar) {
                            ed.picking_avatar = true;
                        }
                    });
                    ui.add_space(10.0);
                    let full = ui.available_width();
                    field_label(ui, tr.t("nickname"));
                    let r_label = if streamer {
                        starred_field(ui, &mut ed.label, tr.t("nickname_hint"), full)
                    } else {
                        text_field(ui, &mut ed.label, tr.t("nickname_hint"), full, false)
                    };
                    if ed.id.is_none()
                        && ed.label.is_empty()
                        && ed.username.is_empty()
                        && !ui.ctx().memory(|m| m.focused().is_some())
                    {
                        r_label.request_focus();
                    }
                    field_label(ui, tr.t("username"));
                    let r_user =
                        text_field(ui, &mut ed.username, tr.t("username_hint"), full, streamer);
                    field_label(ui, tr.t("password"));
                    let tips = (tr.t("show_password"), tr.t("hide_password"));
                    let r_pass = password_field(
                        ui,
                        &mut ed.password,
                        &mut ed.show_password,
                        tips,
                        !streamer,
                    );
                    if platform::input::caps_lock_on() && r_pass.has_focus() {
                        callout(ui, Icon::ArrowUp, tr.t("caps_lock"), WARNING);
                    }
                    field_label(ui, tr.t("pick_game"));
                    if let Some(g) =
                        game_picker(ui, "editor_game", games::by_id(ed.game), full, &status)
                    {
                        ed.game = g;
                    }
                    field_label(ui, tr.t("shortcut"));
                    let edit = hotkeys::shortcut_field(ui, tr, ed.hotkey, &mut ed.capturing, full);
                    match edit {
                        Some(hotkeys::ShortcutEdit::Set(c)) => {
                            ed.hotkey = Some(c);
                            ed.error = None;
                        }
                        Some(hotkeys::ShortcutEdit::Cleared) => {
                            ed.hotkey = None;
                            ed.error = None;
                        }
                        Some(hotkeys::ShortcutEdit::Rejected(why)) => {
                            ed.error = Some(hotkeys::rejected_text(tr, why));
                        }
                        None => {}
                    }
                    ui.label(
                        RichText::new(tr.t("shortcut_hint"))
                            .font(font(13.0))
                            .color(palette().muted),
                    );
                    if let Some(err) = &ed.error {
                        callout(ui, Icon::Warning, err, theme::ERROR);
                    }
                    (r_label, r_user, r_pass)
                });
                ui.add_space(10.0);
                match button_pair_icon(ui, tr.t("cancel"), Icon::Check, tr.t("save"), GREEN) {
                    (true, _) => action = EditorAction::Cancel,
                    (_, true) => action = EditorAction::Save,
                    _ => {}
                }
                if ed.id.is_some() {
                    ui.add_space(8.0);
                    let full = ui.available_width();
                    if button(
                        ui,
                        Some(Icon::Trash),
                        tr.t("delete"),
                        Tone::Danger,
                        full,
                        CONTROL_H,
                    )
                    .clicked()
                    {
                        action = EditorAction::Delete;
                    }
                }
                if submitted(ui, &r_user) || submitted(ui, &r_pass) || submitted(ui, &r_label) {
                    action = EditorAction::Save;
                }
            });
        drop(status);
        if r.should_close() && matches!(action, EditorAction::None) && self.confirm_delete.is_none()
        {
            action = EditorAction::Cancel;
        }

        match action {
            EditorAction::None => {}
            EditorAction::Cancel => self.editor = None,
            EditorAction::Delete => self.confirm_delete = ed.id,
            EditorAction::Save => {
                if ed.username.trim().is_empty() || ed.password.is_empty() {
                    ed.error = Some(tr.t("err_fill_all").into());
                    return;
                }
                ed.capturing = false;
                let (id, hotkey) = (ed.id, ed.hotkey);
                if let Some(combo) = hotkey
                    && let Err(e) = self.claim_hotkey(id, combo)
                {
                    if let Some(ed) = &mut self.editor {
                        ed.error = Some(e);
                    }
                    return;
                }
                let Some(ed) = self.editor.take() else { return };
                let Some(vault) = &mut self.vault else { return };
                let account = Account {
                    id: ed.id.unwrap_or(0),
                    label: ed.label.trim().to_owned(),
                    username: ed.username.trim().to_owned(),
                    password: (*ed.password).clone(),
                    game: ed.game.to_owned(),
                    last_used: 0,
                    avatar: Some(ed.avatar),
                    puuid: None,
                };
                match ed
                    .id
                    .and_then(|id| vault.data.accounts.iter_mut().find(|a| a.id == id))
                {
                    Some(slot) => {
                        let last_used = slot.last_used;
                        // Another username is another Riot account.
                        let same = slot.username == account.username;
                        if !same {
                            self.lol.cancel(slot.id);
                        }
                        let puuid = same.then(|| slot.puuid.take()).flatten();
                        *slot = account;
                        slot.last_used = last_used;
                        slot.puuid = puuid;
                    }
                    None => vault.add(account),
                }
                // `add` hands out the next id
                let id = ed.id.unwrap_or(vault.data.next_id);
                self.persist();
                self.store_hotkey(id, hotkey);
            }
        }
    }

    pub(super) fn delete_dialog(&mut self) {
        let Some(id) = self.confirm_delete else {
            return;
        };
        let Some(name) = self
            .vault
            .as_ref()
            .and_then(|v| v.data.accounts.iter().find(|a| a.id == id))
            .map(|a| display_name(a, self.streamer()))
        else {
            self.confirm_delete = None;
            return;
        };
        let tr = &self.tr;
        let (mut cancel, mut confirm) = (false, false);
        let r = Modal::new(Id::unique("delete"))
            .frame(modal_frame())
            .show(&self.ctx, |ui| {
                ui.set_width(MODAL_W - 40.0);
                ui.vertical_centered(|ui| hero_icon(ui, Icon::Trash, theme::ERROR));
                ui.add_space(8.0);
                modal_header(ui, &tr.tf("delete_confirm", &[("name", &name)]), None);
                (cancel, confirm) = button_pair(ui, tr.t("cancel"), tr.t("delete"), theme::ERROR);
            });
        if confirm {
            self.lol.cancel(id);
            if let Some(v) = &mut self.vault {
                let accounts = &mut v.data.accounts;
                let puuid = accounts
                    .iter()
                    .find(|a| a.id == id)
                    .and_then(|a| a.puuid.clone());
                accounts.retain(|a| a.id != id);
                // The same Riot account may be saved again for another game.
                if let Some(puuid) = puuid
                    && !accounts.iter().any(|a| a.puuid.as_ref() == Some(&puuid))
                {
                    self.lol.forget_player(&puuid);
                }
            }
            self.confirm_delete = None;
            self.editor = None;
            self.persist();
            self.store_hotkey(id, None);
        } else if cancel || r.should_close() {
            self.confirm_delete = None;
        }
    }
}
