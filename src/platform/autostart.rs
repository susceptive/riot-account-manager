//! "Start with Windows" via a Task Scheduler logon task.
//!
//! The app always runs as administrator, and Windows skips elevated programs
//! under the `Run` registry key at sign-in. A logon task with highest
//! privileges starts it elevated without a UAC prompt.
//!
//! The task is only written when the user turns the option on, or when the
//! exe has moved since. Rewriting a logon task on every launch is what
//! malware does to keep itself installed, and Defender treats it that way.

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::System::TaskScheduler::{
    IExecAction, ITaskFolder, ITaskService, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN,
    TaskScheduler,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, Interface};

const TASK: &str = "Riot Account Manager";
/// Passed by the logon task so the app starts quietly in the tray.
pub const TRAY_ARG: &str = "--tray";

struct Com(bool);

impl Com {
    fn init() -> Self {
        // SAFETY: plain COM initialization; a thread that already has another
        // apartment type gets RPC_E_CHANGED_MODE and keeps using it.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
    }
}

/// Runs `f` on the root task folder. COM objects must not outlive the call.
fn with_root<R>(
    f: impl FnOnce(&ITaskFolder) -> windows::core::Result<R>,
) -> windows::core::Result<R> {
    let _com = Com::init();
    // SAFETY: COM is initialized on this thread for the lifetime of `_com`,
    // which is dropped after every interface created here.
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let empty = VARIANT::default();
        service.Connect(&empty, &empty, &empty, &empty)?;
        f(&service.GetFolder(&BSTR::from("\\"))?)
    }
}

/// The exe the task starts, if the task exists.
fn registered_exe() -> Option<String> {
    with_root(|root| {
        // SAFETY: interfaces come from the connected task service in `with_root`.
        unsafe {
            let task = root.GetTask(&BSTR::from(TASK))?;
            let action: IExecAction = task.Definition()?.Actions()?.get_Item(1)?.cast()?;
            let mut path = BSTR::new();
            action.Path(&mut path)?;
            Ok(String::from_utf16_lossy(&path))
        }
    })
    .ok()
}

pub fn is_enabled() -> bool {
    registered_exe().is_some()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn task_xml(exe: &str, user: &str) -> String {
    let (exe, user) = (xml_escape(exe), xml_escape(user));
    // No time limit and no battery conditions: the app stays in the tray.
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Starts Riot Account Manager in the tray when you sign in to Windows.</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>{TRAY_ARG}</Arguments>
    </Exec>
  </Actions>
</Task>"#
    )
}

fn current_exe() -> Result<String, String> {
    std::env::current_exe()
        .map(|p| p.display().to_string())
        .map_err(|e| e.to_string())
}

fn register(exe: &str) -> Result<(), String> {
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(domain), Ok(name)) => format!("{domain}\\{name}"),
        _ => return Err("current user unknown".into()),
    };
    with_root(|root| {
        let empty = VARIANT::default();
        // SAFETY: interfaces come from the connected task service in `with_root`.
        unsafe {
            root.RegisterTask(
                &BSTR::from(TASK),
                &BSTR::from(task_xml(exe, &user)),
                TASK_CREATE_OR_UPDATE.0,
                &empty,
                &empty,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &empty,
            )
            .map(drop)
        }
    })
    .map_err(|e| e.message())
}

pub fn set_enabled(on: bool) -> Result<(), String> {
    if on {
        return register(&current_exe()?);
    }
    if !is_enabled() {
        return Ok(());
    }
    // SAFETY: the root folder comes from the connected task service in `with_root`.
    with_root(|root| unsafe { root.DeleteTask(&BSTR::from(TASK), 0) }).map_err(|e| e.message())
}

/// Re-points the task at this exe if the exe it starts no longer exists,
/// i.e. the app was moved. Another copy that still exists (an installed one
/// next to a portable one) keeps the task.
pub fn refresh() {
    let Some(registered) = registered_exe() else {
        return;
    };
    // Tasks made by older versions (through schtasks) quote the path.
    if std::path::Path::new(registered.trim_matches('"')).exists() {
        return;
    }
    if let Ok(exe) = current_exe() {
        let _ = register(&exe);
    }
}

#[cfg(test)]
mod tests {
    use super::task_xml;

    #[test]
    fn task_xml_escapes_paths_and_has_no_time_limit() {
        let xml = task_xml(r"C:\Games & Tools\RiotAccountManager.exe", r"PC\name");
        assert!(xml.contains(r"<Command>C:\Games &amp; Tools\RiotAccountManager.exe</Command>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<Arguments>--tray</Arguments>"));
    }
}
