//! System-wide account shortcuts.
//!
//! `RegisterHotKey` without a window binds the hotkey to the calling thread,
//! so one dedicated thread owns every registration and runs the message loop
//! that receives `WM_HOTKEY`. That keeps shortcuts working while the window is
//! hidden in the tray and independent of eframe's own message handling.

use std::collections::HashMap;
use std::fmt;
use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    RegisterHotKey, UnregisterHotKey, VK_LWIN, VK_RWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

/// Modifiers plus one key, e.g. `Ctrl+Alt+1`. Always valid once constructed.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Combo {
    mods: Mods,
    /// Win32 virtual-key code.
    vk: u16,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rejected {
    /// Punctuation and editing keys aren't offered: their virtual-key codes
    /// move with the keyboard layout, or they would break typing.
    UnsupportedKey,
    /// Needs Ctrl, Alt or Win; Shift alone only counts for F-keys, since
    /// Shift+letter would swallow capital letters everywhere.
    NeedsModifier,
    /// Combos Windows users rely on, like Alt+F4.
    Reserved,
}

const NAMED: [(&str, u16); 10] = [
    ("Space", 0x20),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("Insert", 0x2D),
];
const VK_F1: u16 = 0x70;
const VK_F4: u16 = 0x73;
const VK_F24: u16 = 0x87;

/// Virtual-key code for a key name as written in shortcuts ("A", "7", "F5",
/// "PageUp"); the names match `egui::Key::name`. Case-insensitive.
fn key_from_name(name: &str) -> Option<u16> {
    if let [c] = name.as_bytes()
        && c.is_ascii_alphanumeric()
    {
        return Some(u16::from(c.to_ascii_uppercase()));
    }
    if let Some(n) = name
        .strip_prefix(['F', 'f'])
        .and_then(|n| n.parse::<u16>().ok())
        && (1..=24).contains(&n)
        && !name[1..].starts_with('0')
    {
        return Some(VK_F1 + n - 1);
    }
    NAMED
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|&(_, vk)| vk)
}

fn is_function_key(vk: u16) -> bool {
    (VK_F1..=VK_F24).contains(&vk)
}

impl Combo {
    /// `key` is a key name as in [`key_from_name`].
    pub fn new(mods: Mods, key: &str) -> Result<Self, Rejected> {
        let vk = key_from_name(key).ok_or(Rejected::UnsupportedKey)?;
        if !(mods.ctrl || mods.alt || mods.win || (mods.shift && is_function_key(vk))) {
            return Err(Rejected::NeedsModifier);
        }
        let alt_only = Mods {
            alt: true,
            ..Mods::default()
        };
        if mods == alt_only && vk == VK_F4 {
            return Err(Rejected::Reserved);
        }
        Ok(Self { mods, vk })
    }

    /// Reads the form written by `Display`; `None` for anything invalid.
    pub fn parse(s: &str) -> Option<Self> {
        let mut mods = Mods::default();
        let mut parts = s.split('+').map(str::trim);
        let key = parts.next_back()?;
        for part in parts {
            let flag = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => &mut mods.ctrl,
                "alt" => &mut mods.alt,
                "shift" => &mut mods.shift,
                "win" => &mut mods.win,
                _ => return None,
            };
            *flag = true;
        }
        Self::new(mods, key).ok()
    }

    fn modifiers(self) -> HOT_KEY_MODIFIERS {
        let mut m = MOD_NOREPEAT;
        for (on, flag) in [
            (self.mods.ctrl, MOD_CONTROL),
            (self.mods.alt, MOD_ALT),
            (self.mods.shift, MOD_SHIFT),
            (self.mods.win, MOD_WIN),
        ] {
            if on {
                m |= flag;
            }
        }
        m
    }
}

impl fmt::Display for Combo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.mods.ctrl, "Ctrl"),
            (self.mods.alt, "Alt"),
            (self.mods.shift, "Shift"),
            (self.mods.win, "Win"),
        ] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        match self.vk {
            vk if is_function_key(vk) => write!(f, "F{}", vk - VK_F1 + 1),
            vk => match NAMED.iter().find(|&&(_, v)| v == vk) {
                Some((name, _)) => f.write_str(name),
                // letters and digits: the code is the ASCII character
                None => write!(f, "{}", char::from(vk as u8)),
            },
        }
    }
}

/// Whether a Windows key is held. egui doesn't report it as a modifier.
pub fn win_down() -> bool {
    // SAFETY: plain queries; the high bit means "down".
    unsafe { GetKeyState(i32::from(VK_LWIN.0)) < 0 || GetKeyState(i32::from(VK_RWIN.0)) < 0 }
}

struct Request {
    bindings: Vec<(u64, Combo)>,
    reply: Sender<Vec<Combo>>,
}

pub struct Hotkeys {
    thread: u32,
    requests: Sender<Request>,
    /// Account ids whose shortcut was pressed.
    pub presses: Receiver<u64>,
}

impl Hotkeys {
    /// `wake` runs on the hotkey thread after each press is queued.
    pub fn start(wake: impl Fn() + Send + 'static) -> Option<Self> {
        let (requests, request_rx) = channel::<Request>();
        let (press_tx, presses) = channel();
        let (ready_tx, ready) = channel();
        std::thread::spawn(move || {
            let mut msg = MSG::default();
            // SAFETY: `msg` outlives the calls. The peek creates this thread's
            // message queue so PostThreadMessageW can reach it.
            unsafe {
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                let _ = ready_tx.send(GetCurrentThreadId());
            }
            let mut table = Table::default();
            // 0 is WM_QUIT, -1 an error; neither should happen for a thread queue.
            // SAFETY: `msg` outlives the call.
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
                match msg.message {
                    WM_HOTKEY => {
                        if let Some(account) = table.account(msg.wParam.0 as i32)
                            && press_tx.send(account).is_ok()
                        {
                            wake();
                        }
                    }
                    WM_APP => {
                        for req in request_rx.try_iter() {
                            let _ = req.reply.send(table.apply(&req.bindings));
                        }
                    }
                    _ => {}
                }
            }
        });
        Some(Self {
            thread: ready.recv().ok()?,
            requests,
            presses,
        })
    }

    /// Makes `bindings` (account id, combo) the registered set, keeping the
    /// registrations that stay. Returns the combos Windows refused, i.e. ones
    /// another app already holds.
    pub fn set(&self, bindings: &[(u64, Combo)]) -> Vec<Combo> {
        let refuse_all = || bindings.iter().map(|&(_, c)| c).collect();
        let (reply, answer) = channel();
        let req = Request {
            bindings: bindings.to_vec(),
            reply,
        };
        if self.requests.send(req).is_err() {
            return refuse_all();
        }
        // SAFETY: plain post to our own thread's queue.
        if unsafe { PostThreadMessageW(self.thread, WM_APP, WPARAM(0), LPARAM(0)) }.is_err() {
            return refuse_all();
        }
        answer.recv().unwrap_or_else(|_| refuse_all())
    }
}

/// Live registrations of the hotkey thread.
#[derive(Default)]
struct Table {
    last_id: i32,
    /// combo -> (registration id, account id)
    live: HashMap<Combo, (i32, u64)>,
}

impl Table {
    fn account(&self, id: i32) -> Option<u64> {
        self.live
            .values()
            .find(|&&(reg, _)| reg == id)
            .map(|&(_, account)| account)
    }

    fn apply(&mut self, want: &[(u64, Combo)]) -> Vec<Combo> {
        self.live.retain(|combo, (id, _)| {
            let keep = want.iter().any(|(_, c)| c == combo);
            if !keep {
                // SAFETY: id was registered on this thread.
                let _ = unsafe { UnregisterHotKey(None, *id) };
            }
            keep
        });
        let mut refused = Vec::new();
        for &(account, combo) in want {
            if let Some(slot) = self.live.get_mut(&combo) {
                slot.1 = account;
                continue;
            }
            // Application hotkey ids must lie in 0..=0xBFFF.
            self.last_id = (self.last_id + 1) % 0xC000;
            // SAFETY: plain registration bound to this thread's queue.
            let ok = unsafe {
                RegisterHotKey(None, self.last_id, combo.modifiers(), u32::from(combo.vk))
            }
            .is_ok();
            if ok {
                self.live.insert(combo, (self.last_id, account));
            } else {
                refused.push(combo);
            }
        }
        refused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(ctrl: bool, alt: bool, shift: bool, win: bool) -> Mods {
        Mods {
            ctrl,
            alt,
            shift,
            win,
        }
    }

    #[test]
    fn formats_in_fixed_modifier_order_and_parses_back() {
        for (m, key, text) in [
            (mods(true, true, false, false), "1", "Ctrl+Alt+1"),
            (mods(true, false, true, false), "k", "Ctrl+Shift+K"),
            (mods(false, true, true, true), "F12", "Alt+Shift+Win+F12"),
            (mods(true, false, false, false), "PageDown", "Ctrl+PageDown"),
            (mods(false, false, true, false), "F5", "Shift+F5"),
        ] {
            let combo = Combo::new(m, key).unwrap();
            assert_eq!(combo.to_string(), text);
            assert_eq!(Combo::parse(text), Some(combo));
        }
    }

    #[test]
    fn parsing_is_lenient_about_case_order_and_spaces() {
        let expected = Combo::new(mods(true, true, false, false), "Q").unwrap();
        assert_eq!(Combo::parse("alt + control + q"), Some(expected));
        assert_eq!(Combo::parse("ALT+CTRL+Q"), Some(expected));
    }

    #[test]
    fn rejects_malformed_text() {
        for bad in [
            "",
            "Ctrl+",
            "+A",
            "Ctrl+A+B",
            "Hyper+A",
            "Ctrl+F0",
            "Ctrl+F25",
            "Ctrl+F01",
            "Ctrl+;",
            "Ctrl+Enter",
            "Ctrl+Delete",
        ] {
            assert_eq!(Combo::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn needs_a_real_modifier() {
        assert_eq!(
            Combo::new(Mods::default(), "A"),
            Err(Rejected::NeedsModifier)
        );
        assert_eq!(
            Combo::new(Mods::default(), "F7"),
            Err(Rejected::NeedsModifier)
        );
        assert_eq!(
            Combo::new(mods(false, false, true, false), "A"),
            Err(Rejected::NeedsModifier)
        );
        assert!(Combo::new(mods(false, false, true, false), "F7").is_ok());
        assert!(Combo::new(mods(false, false, false, true), "Z").is_ok());
    }

    #[test]
    fn rejects_unsupported_and_reserved_keys() {
        let ctrl = mods(true, false, false, false);
        assert_eq!(Combo::new(ctrl, "Escape"), Err(Rejected::UnsupportedKey));
        assert_eq!(Combo::new(ctrl, "Tab"), Err(Rejected::UnsupportedKey));
        assert_eq!(
            Combo::new(mods(false, true, false, false), "F4"),
            Err(Rejected::Reserved)
        );
        assert!(Combo::new(mods(true, true, false, false), "F4").is_ok());
    }
}
