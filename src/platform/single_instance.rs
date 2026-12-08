//! One running copy per Windows session. A second launch signals the first
//! to show its window, then exits.

use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject,
};
use windows::core::w;

/// Holds the instance mutex for the life of the process.
pub struct Guard(HANDLE);

// SAFETY: the mutex handle is only closed on drop and never used concurrently.
unsafe impl Send for Guard {}

impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: handle owned by this guard.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn show_event() -> Option<HANDLE> {
    // SAFETY: named auto-reset event; creating it again just opens the existing one.
    unsafe { CreateEventW(None, false, false, w!("Local\\RiotAccountManager.Show")).ok() }
}

/// Becomes the running instance, or, if another one runs, asks it to show its
/// window and returns `None`. With `wait`, first gives an exiting instance
/// (e.g. one restarting as administrator) a few seconds to finish.
pub fn acquire(wait: bool) -> Option<Guard> {
    // SAFETY: plain named-mutex creation; GetLastError is read right after it.
    let (mutex, existed) = unsafe {
        // held by the first instance until it exits; a waiting relaunch wakes then
        let m = CreateMutexW(None, true, w!("Local\\RiotAccountManager.Instance")).ok()?;
        (m, GetLastError() == ERROR_ALREADY_EXISTS)
    };
    if !existed {
        return Some(Guard(mutex));
    }
    if wait {
        // SAFETY: waiting on our own mutex handle; ownership is irrelevant, only its release matters.
        let r = unsafe { WaitForSingleObject(mutex, 8_000) };
        if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
            return Some(Guard(mutex));
        }
    }
    if let Some(event) = show_event() {
        // SAFETY: valid event handle, closed right after signaling.
        unsafe {
            let _ = SetEvent(event);
            let _ = CloseHandle(event);
        }
    }
    // SAFETY: we do not keep the mutex.
    unsafe {
        let _ = CloseHandle(mutex);
    }
    None
}

/// Calls `on_show` whenever another launch asks this instance to come forward.
pub fn listen(on_show: impl Fn() + Send + 'static) {
    let Some(event) = show_event() else { return };
    let event = event.0 as usize;
    std::thread::spawn(move || {
        let event = HANDLE(event as *mut core::ffi::c_void);
        loop {
            // SAFETY: the event handle stays open for the life of the process.
            if unsafe { WaitForSingleObject(event, u32::MAX) } == WAIT_OBJECT_0 {
                on_show();
            } else {
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    });
}
