//! One launcher at a time (ruling R10): a named mutex, `Local\DarpLauncher`.
//! A second launcher brings the first one's window to the front and exits,
//! so two launchers never back up, save settings or clear the cache at once.

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::{HSTRING, PCWSTR};

/// The mutex's name: per Windows session.
pub const MUTEX_NAME: &str = r"Local\DarpLauncher";

/// What [`claim`] found.
#[derive(Debug)]
pub enum Claim {
    /// This is the first launcher; it holds the mutex while this is kept.
    First(Held),
    /// Another launcher holds it.
    Second,
}

/// The mutex, closed when dropped. `None`: it could not be made, and this
/// launcher runs without the guard rather than not at all.
#[derive(Debug)]
pub struct Held(Option<HANDLE>);

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            // SAFETY: the handle is this struct's own, closed once.
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
    }
}

/// Claims the named mutex `name` for this process.
pub fn claim(name: &str) -> Claim {
    let name = HSTRING::from(name);
    // SAFETY: a null security descriptor and a NUL-terminated name. The
    // last error is read right after the call, before any other.
    let (made, last) = unsafe {
        let made = CreateMutexW(None, false, PCWSTR(name.as_ptr()));
        (made, GetLastError())
    };
    match made {
        Ok(handle) if last == ERROR_ALREADY_EXISTS => {
            // This handle is to the first launcher's mutex: let it go.
            drop(Held(Some(handle)));
            Claim::Second
        }
        Ok(handle) => Claim::First(Held(Some(handle))),
        Err(_) => Claim::First(Held(None)),
    }
}

/// Brings the window of class `class` (the first launcher's) to the front,
/// restoring it if it is minimised. Nothing when there is none yet (the
/// first launcher is still starting).
pub fn bring_forward(class: &str) {
    let class = HSTRING::from(class);
    // SAFETY: plain calls on a window handle FindWindowW returned.
    unsafe {
        let Ok(hwnd) = FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) else {
            return;
        };
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_launcher_finds_the_first() {
        let name = format!(
            r"Local\DarpLauncherTest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let first = claim(&name);
        assert!(matches!(first, Claim::First(_)), "{first:?}");
        assert!(matches!(claim(&name), Claim::Second));
        assert!(
            matches!(claim(&name), Claim::Second),
            "a second look changes nothing"
        );
        // Once the first launcher has gone, the next one is first again.
        drop(first);
        assert!(matches!(claim(&name), Claim::First(_)));
        assert_eq!(MUTEX_NAME, r"Local\DarpLauncher");
    }
}
