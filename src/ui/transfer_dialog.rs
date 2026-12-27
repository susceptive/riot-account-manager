use std::collections::{BTreeSet, VecDeque};

use super::*;
use crate::riot_api::RiotApi;

const LEAGUE: &str = "league_of_legends";
/// From League Client starting to the settings being in place; it may patch
/// itself first.
const APPLY_TIMEOUT: Duration = Duration::from_secs(180);
/// Leaves League Client time to send the settings to Riot before the next
/// account closes it.
const SETTLE: Duration = Duration::from_secs(5);

/// "Transfer now".
pub(super) struct TransferRun {
    waiting: VecDeque<u64>,
    current: Option<Target>,
    next_at: Instant,
    applied: Vec<u64>,
    failed: Vec<u64>,
}

struct Target {
    account: u64,
    /// Set once League Client is open.
    give_up: Option<Instant>,
}

impl TransferRun {
    fn record(&mut self, account: u64, applied: bool) {
        if applied {
            self.applied.push(account);
        } else {
            self.failed.push(account);
        }
    }
}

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

    /// Takes the results of the background thread: for the run in progress, or
    /// announced on their own.
    pub(super) fn poll_transfers(&mut self) {
        let mut results: Vec<(u64, bool)> = self.lol.finished.try_iter().collect();
        if let Some(run) = &mut self.transfer_run {
            results.retain(|&(id, applied)| {
                let ours = run.current.as_ref().is_some_and(|c| c.account == id);
                if ours {
                    run.current = None;
                    run.next_at = Instant::now() + SETTLE;
                    run.record(id, applied);
                }
                !ours
            });
            self.advance_transfer_run();
        }
        for (key, wanted) in [("transfer_done", true), ("transfer_failed", false)] {
            let ids: Vec<u64> = results
                .iter()
                .filter(|r| r.1 == wanted)
                .map(|r| r.0)
                .collect();
            let names = self.names_of(&ids);
            if !names.is_empty() {
                self.toast(self.tr.tf(key, &[("name", &names)]));
            }
        }
    }

    fn names_of(&self, ids: &[u64]) -> String {
        let accounts = self.vault.iter().flat_map(|v| &v.data.accounts);
        accounts
            .filter(|a| ids.contains(&a.id))
            .map(|a| display_name(a, self.streamer()))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Signs in to each of `targets` in turn; their transfers are queued.
    fn start_transfer_run(&mut self, targets: Vec<u64>) {
        self.transfer_run = Some(TransferRun {
            waiting: targets.into(),
            current: None,
            next_at: Instant::now(),
            applied: Vec::new(),
            failed: Vec::new(),
        });
    }

    fn advance_transfer_run(&mut self) {
        let Some(run) = &mut self.transfer_run else {
            return;
        };
        // Runs behind the tray too, where nothing else repaints.
        self.ctx.request_repaint_after(Duration::from_millis(500));
        let Some(current) = &mut run.current else {
            if Instant::now() < run.next_at {
                return;
            }
            let Some(account) = run.waiting.pop_front() else {
                return;
            };
            run.current = Some(Target {
                account,
                give_up: None,
            });
            self.open_league_as(account);
            return;
        };
        let id = current.account;
        if let Some(give_up) = current.give_up {
            if Instant::now() >= give_up {
                run.current = None;
                run.record(id, false);
            }
            return;
        }
        match self.launch.as_ref().filter(|l| l.account_id == id) {
            Some(view) => match &view.state {
                LaunchState::Done(_) => current.give_up = Some(Instant::now() + APPLY_TIMEOUT),
                // These would fail, or be refused, for every other target too.
                LaunchState::Failed(
                    LaunchError::ClientClosed
                    | LaunchError::ClientNotFound
                    | LaunchError::NeedsAdmin
                    | LaunchError::Busy(_),
                ) => self.transfer_run = None,
                LaunchState::Failed(_) => {
                    self.launch = None;
                    run.current = None;
                    run.record(id, false);
                }
                _ => {}
            },
            // Refused, or its dialog was closed. What is queued stays queued.
            None => self.transfer_run = None,
        }
    }

    fn open_league_as(&mut self, account: u64) {
        let player = self.player();
        let accounts = self.vault.iter().flat_map(|v| &v.data.accounts);
        let signed_in = player.is_some()
            && accounts
                .filter(|a| a.id == account)
                .any(|a| a.puuid == player)
            && RiotApi::league_client().is_some();
        if !signed_in {
            self.start_launch_of(account, games::by_id(LEAGUE));
        } else if let Some(current) = self
            .transfer_run
            .as_mut()
            .and_then(|run| run.current.as_mut())
        {
            current.give_up = Some(Instant::now() + APPLY_TIMEOUT);
        }
    }

    /// Between two sign-ins, whose own dialog covers the rest, and at the end.
    pub(super) fn transfer_run_dialog(&mut self) {
        let Some(run) = &self.transfer_run else {
            return;
        };
        if self.launch.is_some() {
            return;
        }
        let tr = &self.tr;
        let finished = run.current.is_none() && run.waiting.is_empty();
        let applied = self.names_of(&run.applied);
        let failed = self.names_of(&run.failed);
        let mut close = false;
        Modal::new(Id::unique("transfer_run"))
            .frame(modal_frame())
            .show(&self.ctx, |ui| {
                ui.set_width(MODAL_W);
                modal_header(ui, tr.t("transfer_title"), None);
                if !finished {
                    let next = run.current.as_ref().map(|c| c.account);
                    let next = next.or(run.waiting.front().copied());
                    let name = self.names_of(next.as_slice());
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Spinner::new().size(26.0).color(ACCENT));
                        ui.add_space(8.0);
                        ui.label(tr.tf("transfer_applying", &[("name", &name)]));
                    });
                    ui.add_space(8.0);
                }
                if !applied.is_empty() {
                    let text = tr.tf("transfer_done", &[("name", &applied)]);
                    callout(ui, Icon::Check, &text, SUCCESS);
                }
                if !failed.is_empty() {
                    let text = tr.tf("transfer_failed", &[("name", &failed)]);
                    callout(ui, Icon::Warning, &text, theme::ERROR);
                }
                ui.add_space(8.0);
                let key = if finished { "close" } else { "cancel" };
                close = secondary_button(ui, tr.t(key), ui.available_width(), CONTROL_H).clicked();
            });
        if close {
            self.transfer_run = None;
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

        let (mut later, mut now, mut restore) = (false, false, false);
        let (mut cancel, mut cancel_waiting) = (false, false);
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
                    let undoable = accounts.iter().any(|a| {
                        view.targets.contains(&a.id)
                            && a.puuid.as_deref().is_some_and(|p| self.lol.has_previous(p))
                    });
                    if undoable {
                        ui.add_space(6.0);
                        restore = link(ui, None, tr.t("transfer_restore"), ACCENT).clicked();
                    }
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
                let color = if view.targets.is_empty() {
                    palette().border_strong
                } else {
                    ACCENT
                };
                (later, now) = button_pair_icon(
                    ui,
                    tr.t("transfer_later"),
                    Icon::Transfer,
                    tr.t("transfer_now"),
                    color,
                );
                ui.add_space(4.0);
                cancel =
                    secondary_button(ui, tr.t("cancel"), ui.available_width(), CONTROL_H).clicked();
            });

        if cancel_waiting {
            self.lol.cancel_all();
        }
        let targets: Vec<(u64, Option<String>)> = accounts
            .iter()
            .filter(|a| view.targets.contains(&a.id))
            .map(|a| (a.id, a.puuid.clone()))
            .collect();
        let source = accounts
            .iter()
            .find(|a| Some(a.id) == view.source)
            .and_then(|a| a.puuid.clone());
        if (now || restore)
            && let Some(why) = self.play_block()
        {
            self.toast(why);
        } else if restore {
            let mut ids = Vec::new();
            for (id, puuid) in targets {
                if let Some(puuid) = puuid.filter(|p| self.lol.has_previous(p)) {
                    self.lol.restore(id, &puuid);
                    ids.push(id);
                }
            }
            self.start_transfer_run(ids);
            return;
        } else if (now || later)
            && !targets.is_empty()
            && let Some(source) = source
        {
            let ids: Vec<u64> = targets.iter().map(|t| t.0).collect();
            self.lol.queue(&source, targets);
            if now {
                self.start_transfer_run(ids);
            } else {
                let count = ids.len().to_string();
                self.toast(self.tr.tf("transfer_queued", &[("count", &count)]));
            }
            return;
        }
        if !cancel && !r.should_close() {
            self.transfer = Some(view);
        }
    }
}
