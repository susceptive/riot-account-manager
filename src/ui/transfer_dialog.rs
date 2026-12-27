use std::collections::BTreeSet;

use super::*;

pub(super) struct TransferView {
    source: Option<u64>,
    targets: BTreeSet<u64>,
}

/// The same Riot account, possibly saved twice for two games.
fn same_player(a: &Account, b: &Account) -> bool {
    a.username.eq_ignore_ascii_case(&b.username) || (a.puuid.is_some() && a.puuid == b.puuid)
}

impl App {
    pub(super) fn open_transfer(&mut self) {
        let Some(vault) = &self.vault else { return };
        let player = self.player();
        let accounts = &vault.data.accounts;
        let source = accounts
            .iter()
            .filter(|a| self.has_lol_settings(a))
            .min_by_key(|a| a.puuid != player)
            .map(|a| a.id);
        self.transfer = Some(TransferView {
            source,
            targets: BTreeSet::new(),
        });
    }

    fn has_lol_settings(&self, a: &Account) -> bool {
        a.puuid.as_deref().is_some_and(|p| self.lol.has_saved(p))
    }

    /// Announces transfers the background thread finished.
    pub(super) fn poll_transfers(&mut self) {
        let done: Vec<u64> = self.lol.finished.try_iter().collect();
        let Some(vault) = &self.vault else { return };
        let streamer = self.streamer();
        let names: Vec<String> = vault
            .data
            .accounts
            .iter()
            .filter(|a| done.contains(&a.id))
            .map(|a| display_name(a, streamer))
            .collect();
        if !names.is_empty() {
            self.toast(self.tr.tf("transfer_done", &[("name", &names.join(", "))]));
        }
    }

    pub(super) fn transfer_dialog(&mut self) {
        let Some(mut view) = self.transfer.take() else {
            return;
        };
        let Some(vault) = &self.vault else { return };
        let tr = &self.tr;
        let streamer = self.streamer();
        let accounts = &vault.data.accounts;
        let sources: Vec<&Account> = accounts
            .iter()
            .filter(|a| self.has_lol_settings(a))
            .collect();
        let waiting = self.lol.waiting();
        let waiting: Vec<String> = accounts
            .iter()
            .filter(|a| waiting.contains(&a.id))
            .map(|a| display_name(a, streamer))
            .collect();

        let (mut cancel, mut apply, mut cancel_waiting) = (false, false, false);
        let r = Modal::new(Id::unique("transfer"))
            .frame(modal_frame())
            .show(&self.ctx, |ui| {
                ui.set_width(MODAL_W);
                modal_header(ui, tr.t("transfer_title"), Some(tr.t("transfer_body")));
                let source = sources.iter().find(|a| Some(a.id) == view.source);
                if let Some(source) = source {
                    let full = ui.available_width();
                    field_label(ui, tr.t("transfer_from"));
                    ui.scope(|ui| {
                        ui.spacing_mut().button_padding = vec2(14.0, 12.0);
                        egui::ComboBox::from_id_salt("transfer_source")
                            .selected_text(
                                RichText::new(display_name(source, streamer)).font(font(14.5)),
                            )
                            .width(full)
                            .show_ui(ui, |ui| {
                                for a in &sources {
                                    let item = egui::Button::selectable(
                                        a.id == source.id,
                                        RichText::new(display_name(a, streamer)).font(font(14.5)),
                                    )
                                    .min_size(vec2(full - 12.0, 34.0));
                                    if ui.add(item).clicked() {
                                        view.source = Some(a.id);
                                    }
                                }
                            });
                    });
                    ui.add_space(6.0);
                    field_label(ui, tr.t("transfer_to"));
                    view.targets.retain(|id| {
                        accounts
                            .iter()
                            .any(|a| a.id == *id && !same_player(a, source))
                    });
                    fit_scroll(ui, 420.0, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                            for a in accounts.iter().filter(|a| !same_player(a, source)) {
                                let selected = view.targets.contains(&a.id);
                                if chip(ui, &display_name(a, streamer), selected, ACCENT).clicked()
                                    && !view.targets.remove(&a.id)
                                {
                                    view.targets.insert(a.id);
                                }
                            }
                        });
                    });
                } else {
                    callout(ui, Icon::Info, tr.t("transfer_empty"), WARNING);
                }
                if !waiting.is_empty() {
                    ui.add_space(8.0);
                    let text = tr.tf("transfer_waiting", &[("names", &waiting.join(", "))]);
                    ui.label(RichText::new(text).font(font(13.0)).color(palette().muted));
                    cancel_waiting =
                        link(ui, None, tr.t("transfer_cancel"), palette().muted).clicked();
                }
                ui.add_space(12.0);
                if source.is_none() {
                    cancel = secondary_button(ui, tr.t("close"), ui.available_width(), CONTROL_H)
                        .clicked();
                    return;
                }
                (cancel, apply) = button_pair_icon(
                    ui,
                    tr.t("cancel"),
                    Icon::Transfer,
                    tr.t("transfer_btn"),
                    if view.targets.is_empty() {
                        palette().border_strong
                    } else {
                        ACCENT
                    },
                );
                apply &= !view.targets.is_empty();
            });

        if cancel_waiting {
            self.lol.cancel_all();
        }
        if apply {
            let source = accounts
                .iter()
                .find(|a| Some(a.id) == view.source)
                .and_then(|a| a.puuid.as_deref());
            let targets: Vec<_> = accounts
                .iter()
                .filter(|a| view.targets.contains(&a.id))
                .map(|a| (a.id, a.puuid.clone()))
                .collect();
            let count = targets.len().to_string();
            if let Some(source) = source {
                self.lol.queue(source, targets);
                self.toast(self.tr.tf("transfer_queued", &[("count", &count)]));
            }
        } else if !cancel && !r.should_close() {
            self.transfer = Some(view);
        }
    }
}
