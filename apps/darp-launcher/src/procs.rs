//! Is any Darp runtime running, whoever started it?
//!
//! Saving settings, clearing the cache and backing up must not happen under a running game,
//! whether `play.bat`, a capture script or another launcher started it. The check looks at
//! every process on the machine by image name, so it does not depend on who started it.

use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

/// Image names of the Darp runtime: `larp.exe` in the workspace, `darp-core.exe` in the
/// release package.
const RUNTIME_NAMES: [&str; 2] = ["larp.exe", "darp-core.exe"];

/// What one look at the process list found.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Scan {
    Clear,
    Running,
    /// The process list could not be read; the text says why.
    Unknown(String),
}

/// True when `exe` is a Darp runtime image name, in any case. Exact names only: no path,
/// no extra suffix, no trimming.
pub fn is_runtime_name(exe: &str) -> bool {
    RUNTIME_NAMES
        .iter()
        .any(|name| exe.eq_ignore_ascii_case(name))
}

/// True when any process on the machine is a Darp runtime. Also true when the process list
/// cannot be read: refusing is safer than writing under a running game.
#[allow(dead_code, reason = "Task 13's Play asks it before starting a game")]
pub fn runtime_running() -> bool {
    scan() != Scan::Clear
}

/// `Ok` when no Darp runtime is running; otherwise the message to show, naming `action`
/// (for example `"Changing settings"`). Call it again right before the write.
pub fn guard(action: &str) -> Result<(), String> {
    guard_with(&scan(), action)
}

fn guard_with(scan: &Scan, action: &str) -> Result<(), String> {
    match scan {
        Scan::Clear => Ok(()),
        Scan::Running => Err(format!(
            "A Darp game is running. {action} is only possible while it is closed."
        )),
        Scan::Unknown(why) => Err(format!(
            "Darp could not check whether a Darp game is running ({why}). \
             {action} is only possible while no Darp game is running."
        )),
    }
}

fn scan() -> Scan {
    match process_names() {
        Ok(names) if any_runtime(names.iter().map(String::as_str)) => Scan::Running,
        Ok(_) => Scan::Clear,
        Err(why) => Scan::Unknown(why),
    }
}

fn any_runtime<'a>(names: impl IntoIterator<Item = &'a str>) -> bool {
    names.into_iter().any(is_runtime_name)
}

/// The text of a `szExeFile` buffer, up to its first NUL (or the whole buffer if none).
fn exe_name(buf: &[u16]) -> String {
    let len = buf.iter().position(|&unit| unit == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Closes the snapshot handle however the walk ends.
struct Snapshot(HANDLE);

impl Drop for Snapshot {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful `CreateToolhelp32Snapshot` and is closed
        // only here, once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Image names of every process in a ToolHelp32 snapshot.
fn process_names() -> Result<Vec<String>, String> {
    // SAFETY: plain FFI call with a valid flag; the result is checked for an invalid handle.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|e| format!("process snapshot failed: {}", e.message()))?;
    let snapshot = Snapshot(snapshot);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut names = Vec::new();
    // SAFETY: the handle is a live process snapshot and `entry` is a writable
    // PROCESSENTRY32W whose `dwSize` is set.
    unsafe { Process32FirstW(snapshot.0, &mut entry) }
        .map_err(|e| format!("reading the process list failed: {}", e.message()))?;
    loop {
        names.push(exe_name(&entry.szExeFile));
        // SAFETY: as for `Process32FirstW` above.
        match unsafe { Process32NextW(snapshot.0, &mut entry) } {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(names),
            Err(e) => return Err(format!("reading the process list failed: {}", e.message())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_briefs_cases() {
        assert!(is_runtime_name("LARP.EXE"));
        assert!(is_runtime_name("darp-core.exe"));
        assert!(!is_runtime_name("Darp.exe"));
        assert!(!is_runtime_name("larp.exe.bak"));
    }

    #[test]
    fn runtime_names_match_in_any_case_and_exactly() {
        for yes in ["larp.exe", "Larp.Exe", "DARP-CORE.EXE", "Darp-Core.exe"] {
            assert!(is_runtime_name(yes), "{yes}");
        }
        for no in [
            "",
            "larp",
            "darp-core",
            " larp.exe",
            "larp.exe ",
            "xlarp.exe",
            "darp-core.exe.old",
            "larp-loader.exe",
            "darp.exe",
            r"C:\Darp\bin\larp.exe",
        ] {
            assert!(!is_runtime_name(no), "{no:?}");
        }
    }

    #[test]
    fn any_runtime_looks_at_every_name() {
        assert!(!any_runtime([]));
        assert!(!any_runtime(["System", "explorer.exe", "Darp.exe"]));
        assert!(any_runtime(["System", "explorer.exe", "DARP-CORE.exe"]));
        assert!(any_runtime(["larp.exe"]));
    }

    #[test]
    fn exe_name_stops_at_the_first_nul() {
        let mut buf = [0u16; 260];
        for (slot, unit) in buf.iter_mut().zip("larp.exe".encode_utf16()) {
            *slot = unit;
        }
        buf[9] = u16::from(b'x');
        assert_eq!(exe_name(&buf), "larp.exe");
        assert_eq!(exe_name(&[0u16; 260]), "");
        let full = [u16::from(b'a'); 260];
        assert_eq!(exe_name(&full), "a".repeat(260));
    }

    #[test]
    fn guard_message_when_running() {
        assert_eq!(
            guard_with(&Scan::Running, "Changing settings"),
            Err(
                "A Darp game is running. Changing settings is only possible while it is closed."
                    .to_string()
            )
        );
        assert_eq!(
            guard_with(&Scan::Running, "Clearing the cache"),
            Err(
                "A Darp game is running. Clearing the cache is only possible while it is closed."
                    .to_string()
            )
        );
    }

    #[test]
    fn guard_allows_when_clear() {
        assert_eq!(guard_with(&Scan::Clear, "Backing up"), Ok(()));
    }

    #[test]
    fn guard_refuses_when_the_list_cannot_be_read() {
        assert_eq!(
            guard_with(
                &Scan::Unknown("Access is denied.".to_string()),
                "Backing up"
            ),
            Err(
                "Darp could not check whether a Darp game is running (Access is denied.). \
                 Backing up is only possible while no Darp game is running."
                    .to_string()
            )
        );
    }

    /// Checks that the snapshot works by finding this test process itself. It says nothing
    /// about whether a game is running, so it holds while the owner plays.
    #[test]
    fn the_process_list_holds_this_test_process() {
        let exe = std::env::current_exe().expect("current exe");
        let own = exe
            .file_name()
            .expect("file name")
            .to_string_lossy()
            .into_owned();
        let names = process_names().expect("process snapshot");
        assert!(
            names.iter().any(|n| n.eq_ignore_ascii_case(&own)),
            "{own} not among {} processes",
            names.len()
        );
    }
}
