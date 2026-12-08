//! Left click on the icon shows the window. The menu has a "Choose account"
//! submenu plus Open and Quit.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, ViewportCommand};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::i18n::I18n;

#[derive(Clone, PartialEq, Eq)]
pub enum AccountList {
    /// Vault locked, names unknown.
    Locked,
    /// (account id, menu label) entries; `blocked` explains why picking is off
    /// (queued, in select or in a match).
    Accounts {
        items: Vec<(u64, String)>,
        blocked: Option<String>,
    },
}

pub struct Tray {
    _icon: TrayIcon,
    accounts_menu: Submenu,
    open: MenuItem,
    quit: MenuItem,
    /// Entries currently inside the "Choose account" submenu.
    section: Vec<MenuItem>,
    shown: Option<AccountList>,
    locked_text: String,
    empty_text: String,
    ids: Arc<Mutex<HashMap<MenuId, u64>>>,
    /// Account ids picked from the menu.
    pub picks: Receiver<u64>,
}

pub fn show(ctx: &egui::Context) {
    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(ViewportCommand::Focus);
    ctx.request_repaint();
}

fn icon() -> Option<Icon> {
    let img = image::load_from_memory_with_format(
        include_bytes!("../../assets/app.png"),
        image::ImageFormat::Png,
    )
    .ok()?
    .resize(32, 32, image::imageops::FilterType::Lanczos3)
    .to_rgba8();
    Icon::from_rgba(img.to_vec(), 32, 32).ok()
}

impl Tray {
    /// `quitting` is set when the user picks Quit, so the close request that
    /// follows exits instead of hiding to the tray.
    pub fn create(ctx: &egui::Context, tr: &I18n, quitting: Arc<AtomicBool>) -> Option<Self> {
        let accounts_menu = Submenu::new(tr.t("tray_accounts"), true);
        let open = MenuItem::new(tr.t("tray_open"), true, None);
        let quit = MenuItem::new(tr.t("tray_quit"), true, None);
        let menu = Menu::with_items(&[
            &accounts_menu,
            &PredefinedMenuItem::separator(),
            &open,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .ok()?;

        let icon = TrayIconBuilder::new()
            .with_icon(icon()?)
            .with_tooltip("Riot Account Manager")
            .with_menu(Box::new(menu.clone()))
            .with_menu_on_left_click(false)
            .build()
            .ok()?;

        let c = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| match e {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => show(&c),
            _ => {}
        }));

        let ids: Arc<Mutex<HashMap<MenuId, u64>>> = Arc::default();
        let (tx, picks) = channel();
        let c = ctx.clone();
        let (open_id, quit_id, lookup) = (open.id().clone(), quit.id().clone(), ids.clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            if e.id == open_id {
                show(&c);
            } else if e.id == quit_id {
                quitting.store(true, Ordering::SeqCst);
                c.send_viewport_cmd(ViewportCommand::Close);
                c.request_repaint();
            } else if let Some(id) = lookup.lock().ok().and_then(|m| m.get(&e.id).copied()) {
                let _ = tx.send(id);
                c.request_repaint();
            }
        })));

        Some(Self {
            _icon: icon,
            accounts_menu,
            open,
            quit,
            section: Vec::new(),
            shown: None,
            locked_text: tr.t("tray_locked").to_owned(),
            empty_text: tr.t("empty_title").to_owned(),
            ids,
            picks,
        })
    }

    pub fn set_language(&mut self, tr: &I18n) {
        self.accounts_menu.set_text(tr.t("tray_accounts"));
        self.open.set_text(tr.t("tray_open"));
        self.quit.set_text(tr.t("tray_quit"));
        self.locked_text = tr.t("tray_locked").to_owned();
        self.empty_text = tr.t("empty_title").to_owned();
        self.shown = None; // rebuild the account list with the new text
    }

    /// No-op when nothing changed.
    pub fn set_accounts(&mut self, list: AccountList) {
        if self.shown.as_ref() == Some(&list) {
            return;
        }
        for item in self.section.drain(..) {
            let _ = self.accounts_menu.remove(&item);
        }
        let mut ids = self.ids.lock().unwrap_or_else(|e| e.into_inner());
        ids.clear();
        self.section = match &list {
            AccountList::Locked => vec![MenuItem::new(&self.locked_text, false, None)],
            AccountList::Accounts { items, .. } if items.is_empty() => {
                vec![MenuItem::new(&self.empty_text, false, None)]
            }
            AccountList::Accounts { items, blocked } => blocked
                .iter()
                .map(|why| MenuItem::new(why, false, None))
                .chain(items.iter().map(|(id, label)| {
                    let item = MenuItem::new(label, blocked.is_none(), None);
                    ids.insert(item.id().clone(), *id);
                    item
                }))
                .collect(),
        };
        for item in &self.section {
            let _ = self.accounts_menu.append(item);
        }
        self.shown = Some(list);
    }
}
