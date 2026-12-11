//! Global account shortcuts: registration from settings, capture in the
//! editor, and presses from anywhere.

use super::*;
use crate::platform::hotkey::{Combo, Mods, Rejected};

/// What happened in the shortcut field this frame.
pub(super) enum ShortcutEdit {
    Set(Combo),
    Cleared,
    Rejected(Rejected),
}

pub(super) fn rejected_text(tr: &I18n, r: Rejected) -> String {
    match r {
        Rejected::NeedsModifier => tr.t("err_shortcut_modifier"),
        Rejected::UnsupportedKey => tr.t("err_shortcut_key"),
        Rejected::Reserved => tr.t("err_shortcut_reserved"),
    }
    .to_owned()
}

/// Click to record; then the next key pressed with modifiers becomes the
/// shortcut, Esc cancels and Backspace/Delete clears.
pub(super) fn shortcut_field(
    ui: &mut Ui,
    tr: &I18n,
    current: Option<Combo>,
    capturing: &mut bool,
    width: f32,
) -> Option<ShortcutEdit> {
    let mut edit = if *capturing {
        capture(ui, capturing)
    } else {
        None
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let clear = current.is_some() && !*capturing;
        let field_w = if clear {
            width - CONTROL_H - 8.0
        } else {
            width
        };
        let (rect, r) = ui.allocate_exact_size(vec2(field_w, CONTROL_H), Sense::click());
        let p = palette();
        let stroke = if *capturing {
            Stroke::new(1.5, ACCENT)
        } else if r.hovered() {
            Stroke::new(1.0, p.border_strong)
        } else {
            Stroke::new(1.0, p.border)
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(theme::RADIUS),
            p.field,
            stroke,
            egui::StrokeKind::Inside,
        );
        let icon_rect =
            Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), vec2(17.0, 17.0));
        let icon_color = if *capturing { ACCENT } else { p.muted };
        icons::paint(painter, Icon::Keyboard, icon_rect, icon_color);
        let (text, font_id, color) = match current {
            _ if *capturing => (tr.t("shortcut_press").to_owned(), font(15.0), ACCENT),
            Some(c) => (c.to_string(), bold(15.5), p.text),
            None => (
                tr.t("shortcut_none").to_owned(),
                font(15.0),
                p.muted.gamma_multiply(0.7),
            ),
        };
        painter.text(
            pos2(rect.left() + 44.0, rect.center().y),
            Align2::LEFT_CENTER,
            text,
            font_id,
            color,
        );
        let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
        if r.clicked() {
            *capturing = !*capturing;
            // next frame unregisters the shortcuts, before any key comes in
            ui.ctx().request_repaint();
        } else if r.clicked_elsewhere() {
            *capturing = false;
        }
        if clear && icon_button(ui, Icon::Close, tr.t("shortcut_clear")).clicked() {
            edit = Some(ShortcutEdit::Cleared);
        }
    });
    edit
}

/// Takes this frame's key presses out of the input, so Esc doesn't also
/// close the dialog and Enter doesn't submit it.
fn capture(ui: &Ui, capturing: &mut bool) -> Option<ShortcutEdit> {
    let win = platform::hotkey::win_down();
    let mut edit = None;
    ui.input_mut(|i| {
        i.events.retain(|e| {
            let egui::Event::Key {
                key,
                physical_key,
                pressed,
                modifiers,
                ..
            } = e
            else {
                return true;
            };
            if !*pressed || !*capturing {
                return false;
            }
            let bare = modifiers.is_none() && !win;
            match key {
                egui::Key::Escape if bare => *capturing = false,
                egui::Key::Backspace | egui::Key::Delete if bare => {
                    *capturing = false;
                    edit = Some(ShortcutEdit::Cleared);
                }
                _ => {
                    let mods = Mods {
                        ctrl: modifiers.ctrl,
                        alt: modifiers.alt,
                        shift: modifiers.shift,
                        win,
                    };
                    // With Ctrl+Alt (AltGr) the logical key may be a symbol
                    // ("Ctrl+Alt+1" types "~" on some layouts); fall back to
                    // the key's position.
                    let combo = match (Combo::new(mods, key.name()), physical_key) {
                        (Err(Rejected::UnsupportedKey), Some(pk)) => Combo::new(mods, pk.name()),
                        (combo, _) => combo,
                    };
                    match combo {
                        Ok(c) => {
                            *capturing = false;
                            edit = Some(ShortcutEdit::Set(c));
                        }
                        Err(r) => edit = Some(ShortcutEdit::Rejected(r)),
                    }
                }
            }
            false
        });
    });
    edit
}

impl App {
    /// Shortcuts from settings; entries that no longer parse are skipped.
    fn hotkey_bindings(&self) -> Vec<(u64, Combo)> {
        self.settings
            .hotkeys
            .iter()
            .filter_map(|(&id, s)| Some((id, Combo::parse(s)?)))
            .collect()
    }

    fn capturing_hotkey(&self) -> bool {
        self.editor.as_ref().is_some_and(|e| e.capturing)
    }

    /// Registers the shortcuts in settings, or none while the editor records
    /// one: a registered combo never reaches the window. Returns the combos
    /// other apps hold.
    fn sync_hotkeys(&mut self) -> Vec<Combo> {
        self.hotkeys_paused = self.capturing_hotkey();
        let Some(h) = &self.hotkeys else {
            return Vec::new();
        };
        let bindings = if self.hotkeys_paused {
            Vec::new()
        } else {
            self.hotkey_bindings()
        };
        h.set(&bindings)
    }

    /// Startup registration; tells which shortcuts another app holds.
    pub(super) fn register_hotkeys(&mut self) {
        let refused = self.sync_hotkeys();
        if !refused.is_empty() {
            let list: Vec<String> = refused.iter().map(Combo::to_string).collect();
            let msg = self
                .tr
                .tf("err_shortcut_taken", &[("combo", &list.join(", "))]);
            self.toast(msg);
        }
    }

    /// Per frame: follows capture mode and handles presses.
    pub(super) fn poll_hotkeys(&mut self, ctx: &egui::Context) {
        if self.capturing_hotkey() != self.hotkeys_paused {
            self.sync_hotkeys();
        }
        let pressed = self
            .hotkeys
            .as_ref()
            .and_then(|h| h.presses.try_iter().last());
        // A press racing the unregistration is the combo being recorded.
        if let Some(id) = pressed
            && !self.hotkeys_paused
        {
            self.launch_from_background(ctx, id);
        }
    }

    /// Tray pick or shortcut: shows the window and launches like Play. While
    /// locked, the unlock screen comes up and the launch follows the unlock,
    /// so a shortcut never bypasses the master password.
    pub(super) fn launch_from_background(&mut self, ctx: &egui::Context, id: u64) {
        tray::show(ctx);
        if self.vault.is_some() {
            self.start_launch(id);
        } else {
            self.pending_launch = Some(id);
        }
    }

    /// Checks `combo` for account `id` (`None`: not saved yet) against the
    /// other accounts and other apps and registers it. `Err` holds the
    /// message for the editor.
    pub(super) fn claim_hotkey(&mut self, id: Option<u64>, combo: Combo) -> Result<(), String> {
        let streamer = self.streamer();
        let owner = self.vault.iter().flat_map(|v| &v.data.accounts).find(|a| {
            Some(a.id) != id
                && self
                    .settings
                    .hotkeys
                    .get(&a.id)
                    .and_then(|s| Combo::parse(s))
                    == Some(combo)
        });
        if let Some(other) = owner {
            let name = display_name(other, streamer);
            return Err(self.tr.tf("err_shortcut_duplicate", &[("name", &name)]));
        }
        let taken = self
            .tr
            .tf("err_shortcut_taken", &[("combo", &combo.to_string())]);
        let Some(h) = &self.hotkeys else {
            return Err(taken);
        };
        let mut bindings: Vec<_> = self
            .hotkey_bindings()
            .into_iter()
            .filter(|&(a, _)| Some(a) != id)
            .collect();
        // A new account has no id yet; vault ids start at 1, so 0 matches nothing.
        bindings.push((id.unwrap_or(0), combo));
        if h.set(&bindings).contains(&combo) {
            self.sync_hotkeys();
            return Err(taken);
        }
        Ok(())
    }

    /// Sets or clears `id`'s shortcut in settings and re-registers.
    pub(super) fn store_hotkey(&mut self, id: u64, combo: Option<Combo>) {
        let text = combo.map(|c| c.to_string());
        if self.settings.hotkeys.get(&id) == text.as_ref() {
            return;
        }
        match text {
            Some(t) => self.settings.hotkeys.insert(id, t),
            None => self.settings.hotkeys.remove(&id),
        };
        self.settings.save();
        self.sync_hotkeys();
    }

    pub(super) fn hotkey_of(&self, id: u64) -> Option<Combo> {
        self.settings.hotkeys.get(&id).and_then(|s| Combo::parse(s))
    }

    /// After unlocking: drops shortcuts of accounts the vault doesn't have
    /// (e.g. a vault restored from elsewhere).
    pub(super) fn prune_hotkeys(&mut self) {
        let Some(v) = &self.vault else { return };
        let before = self.settings.hotkeys.len();
        self.settings
            .hotkeys
            .retain(|id, _| v.data.accounts.iter().any(|a| a.id == *id));
        if self.settings.hotkeys.len() != before {
            self.settings.save();
            self.sync_hotkeys();
        }
    }

    /// Vault reset: its account ids are gone.
    pub(super) fn clear_hotkeys(&mut self) {
        if !self.settings.hotkeys.is_empty() {
            self.settings.hotkeys.clear();
            self.settings.save();
            self.sync_hotkeys();
        }
    }
}
