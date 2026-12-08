use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows::core::PWSTR;

pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
}

pub fn list() -> Vec<ProcessInfo> {
    let mut out = Vec::new();
    // SAFETY: the snapshot handle is closed below; the entry struct is sized as the API requires.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap, &mut entry).is_ok();
        while ok {
            out.push(ProcessInfo {
                pid: entry.th32ProcessID,
                name: super::from_wide(&entry.szExeFile),
            });
            ok = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

fn matches(name: &str, names: &[&str]) -> bool {
    names.iter().any(|n| n.eq_ignore_ascii_case(name))
}

pub fn pids_named(names: &[&str]) -> Vec<u32> {
    list()
        .into_iter()
        .filter(|p| matches(&p.name, names))
        .map(|p| p.pid)
        .collect()
}

/// First of `names`, in that order, that is running.
pub fn first_running<'a>(names: &[&'a str]) -> Option<&'a str> {
    let procs = list();
    names
        .iter()
        .copied()
        .find(|n| procs.iter().any(|p| matches(&p.name, &[n])))
}

pub fn image_path(pid: u32) -> Option<std::path::PathBuf> {
    // SAFETY: the handle is closed after use; the buffer outlives the call.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
                .is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]).into())
    }
}

pub fn kill_pids(pids: &[u32], wait_ms: u32) {
    for &pid in pids {
        // SAFETY: handle is closed after use; failures (already exited, access denied) are skipped.
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                if TerminateProcess(h, 0).is_ok() {
                    WaitForSingleObject(h, wait_ms);
                }
                let _ = CloseHandle(h);
            }
        }
    }
}
