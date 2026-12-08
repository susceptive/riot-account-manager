//! Finding the Riot Client sign-in fields through UI Automation.
//!
//! Riot Client is Electron. Chromium only exposes DOM inputs as UIA Edit
//! controls after a UIA client queries the window (password input has
//! `IsPassword`), so polling is also what wakes up the accessibility tree.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
    TreeScope_Descendants, UIA_ControlTypePropertyId, UIA_EditControlTypeId,
};

pub struct ComGuard(bool);

impl ComGuard {
    pub fn init() -> Self {
        // SAFETY: balanced by CoUninitialize in Drop when initialization succeeded.
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful CoInitializeEx above on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

pub struct LoginFields {
    pub username: IUIAutomationElement,
    pub password: IUIAutomationElement,
}

pub struct Automation {
    uia: IUIAutomation,
    edits: IUIAutomationCondition,
}

impl Automation {
    /// Requires a live [`ComGuard`] on this thread.
    pub fn new() -> windows::core::Result<Self> {
        // SAFETY: COM is initialized by the caller; arguments are valid.
        unsafe {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let edits = uia.CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_EditControlTypeId.0),
            )?;
            Ok(Self { uia, edits })
        }
    }

    /// Visible username and password inputs, if the sign-in form is showing.
    pub fn login_fields(&self, hwnd: HWND) -> Option<LoginFields> {
        // SAFETY: COM calls on interfaces owned by self; errors map to None.
        unsafe {
            let root = self.uia.ElementFromHandle(hwnd).ok()?;
            let all = root.FindAll(TreeScope_Descendants, &self.edits).ok()?;
            let mut username = None;
            for i in 0..all.Length().ok()? {
                let el = all.GetElement(i).ok()?;
                let offscreen = el.CurrentIsOffscreen().map(|b| b.as_bool()).unwrap_or(true);
                let enabled = el.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(false);
                if offscreen || !enabled {
                    continue;
                }
                if el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false) {
                    return username.map(|username| LoginFields {
                        username,
                        password: el,
                    });
                }
                username = Some(el);
            }
            None
        }
    }
}

pub fn focus(el: &IUIAutomationElement) -> bool {
    // SAFETY: COM call on a live element.
    unsafe { el.SetFocus().is_ok() }
}
