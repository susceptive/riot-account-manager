use std::time::Duration;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY, VK_A, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_MENU,
    VK_RETURN, VK_TAB,
};

fn key(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send(inputs: &[INPUT]) {
    // SAFETY: `inputs` is a valid slice of fully initialized INPUT records.
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
}

fn tap(vk: VIRTUAL_KEY) {
    send(&[
        key(vk, 0, KEYBD_EVENT_FLAGS(0)),
        key(vk, 0, KEYEVENTF_KEYUP),
    ]);
}

pub fn tap_alt() {
    tap(VK_MENU);
}

pub fn tab() {
    tap(VK_TAB);
}

pub fn enter() {
    tap(VK_RETURN);
}

pub fn clear_field() {
    let none = KEYBD_EVENT_FLAGS(0);
    send(&[
        key(VK_CONTROL, 0, none),
        key(VK_A, 0, none),
        key(VK_A, 0, KEYEVENTF_KEYUP),
        key(VK_CONTROL, 0, KEYEVENTF_KEYUP),
    ]);
    tap(VK_BACK);
}

/// Sends `text` as Unicode keystrokes, so keyboard layout and Caps Lock don't
/// matter. Stops and returns false as soon as `keep_going()` does.
pub fn type_text_while(text: &str, keep_going: impl Fn() -> bool) -> bool {
    for unit in text.encode_utf16() {
        if !keep_going() {
            return false;
        }
        send(&[
            key(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE),
            key(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
        ]);
        std::thread::sleep(Duration::from_millis(8));
    }
    true
}

pub fn caps_lock_on() -> bool {
    // SAFETY: plain query; low bit is the toggle state.
    unsafe { GetKeyState(VK_CAPITAL.0 as i32) & 1 == 1 }
}
