//! Process crash and hang minidumps (`.dmp`), written beside the runtime logs.
//!
//! The title's own crash handler writes a dump only when it crashes, and its
//! hang watchdog (`+0x23cf683`) faults on purpose only after 30 s without a
//! heartbeat — often after the interesting thread has moved on. So:
//! - an unhandled exception writes a `crash` dump ([`write`] from
//!   [`crate::crash::report_unhandled`], after the text report is persisted to
//!   `crashes.log` and skipping `EXCEPTION_STACK_OVERFLOW`);
//! - a Rust panic writes a `panic` dump (capped at [`MAX_PANIC_DUMPS`] per
//!   process so repeating caught panics never stutter or fill disk);
//! - [`watch_for_hangs`] writes a `hang` dump once frames stop advancing for
//!   `LARP_STALL_S` seconds (20 by default, 0 off), before the title's
//!   watchdog fires, and again on a later stall (at most [`MAX_HANG_DUMPS`]).
//!
//! `dbghelp.dll!MiniDumpWriteDump` is loaded dynamically from `System32` once
//! at startup ([`write_dumps_to`]) so the binary has no link-time dependency
//! on `dbghelp.lib` and never acquires the Windows loader lock inside an
//! exception handler.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Diagnostics::Debug::{
    EXCEPTION_POINTERS, MINIDUMP_EXCEPTION_INFORMATION, MINIDUMP_TYPE, MiniDumpWithDataSegs,
    MiniDumpWithFullMemoryInfo, MiniDumpWithHandleData, MiniDumpWithIndirectlyReferencedMemory,
    MiniDumpWithProcessThreadData, MiniDumpWithThreadInfo, MiniDumpWithUnloadedModules,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId,
};

/// Hang dumps written per process at most.
pub(crate) const MAX_HANG_DUMPS: u32 = 3;

/// Panic dumps written per process at most (guards against repeating caught panics).
pub(crate) const MAX_PANIC_DUMPS: u32 = 2;

/// Default seconds without a new frame before a hang dump is written.
const DEFAULT_HANG_SECS: u64 = 20;

type MiniDumpWriteDumpFn = unsafe extern "system" fn(
    hprocess: HANDLE,
    processid: u32,
    hfile: HANDLE,
    dumptype: MINIDUMP_TYPE,
    exceptionparam: *const MINIDUMP_EXCEPTION_INFORMATION,
    userstreamparam: *const c_void,
    callbackparam: *const c_void,
) -> i32;

/// Dynamically loaded `System32\dbghelp.dll!MiniDumpWriteDump`, resolved once at startup.
static WRITE_DUMP_FN: OnceLock<Option<MiniDumpWriteDumpFn>> = OnceLock::new();

/// The folder dumps go to; none are written until it is set.
static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Non-blocking serialization guard for `MiniDumpWriteDump` (DbgHelp is not
/// thread-safe, and an exception handler must never block waiting on another
/// thread that may be suspended or stuck).
static DUMP_LOCK: Mutex<()> = Mutex::new(());

/// Monotonic per-process dump counter so concurrent or same-second dumps never collide.
static DUMP_SEQ: AtomicU32 = AtomicU32::new(0);

/// Number of panic dumps already written by this process.
static PANIC_DUMPS: AtomicU32 = AtomicU32::new(0);

fn load_mini_dump_write_dump() -> Option<MiniDumpWriteDumpFn> {
    *WRITE_DUMP_FN.get_or_init(|| {
        // UTF-16 "dbghelp.dll\0"
        const DLL: [u16; 12] = [
            b'd' as u16, b'b' as u16, b'g' as u16, b'h' as u16, b'e' as u16, b'l' as u16,
            b'p' as u16, b'.' as u16, b'd' as u16, b'l' as u16, b'l' as u16, 0,
        ];
        // SAFETY: null-terminated UTF-16 DLL name searched strictly in System32
        // and null-terminated ASCII export name. The module stays loaded for
        // the lifetime of the process so the function pointer remains valid.
        unsafe {
            let module = LoadLibraryExW(
                DLL.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if module.is_null() {
                tracing::warn!("minidump: failed to load System32\\dbghelp.dll");
                return None;
            }
            let proc = GetProcAddress(module, c"MiniDumpWriteDump".as_ptr().cast());
            let Some(proc) = proc else {
                tracing::warn!("minidump: MiniDumpWriteDump not found in dbghelp.dll");
                return None;
            };
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                MiniDumpWriteDumpFn,
            >(proc))
        }
    })
}

/// Configures the output directory for crash and hang `.dmp` files, and
/// pre-loads `System32\dbghelp.dll!MiniDumpWriteDump` ahead of any exception.
///
/// Refuses directories inside the `larp` source tree (`policy.rs`).
pub fn write_dumps_to(dir: PathBuf) -> anyhow::Result<()> {
    larp_core::ensure_outside_repo(&dir)?;
    let _ = DIR.set(dir);
    // Resolve dbghelp.dll now, never inside an exception filter.
    let _ = load_mini_dump_write_dump();
    Ok(())
}

/// Standard minidump flags: threads, stacks, handles, loaded/unloaded modules,
/// image data sections (title globals), memory info, and stack-referenced memory.
pub(crate) fn dump_type() -> MINIDUMP_TYPE {
    MiniDumpWithDataSegs
        | MiniDumpWithHandleData
        | MiniDumpWithIndirectlyReferencedMemory
        | MiniDumpWithProcessThreadData
        | MiniDumpWithThreadInfo
        | MiniDumpWithUnloadedModules
        | MiniDumpWithFullMemoryInfo
}

/// `larp-<unix time>-<pid>-<tid>-<seq>-<reason>.dmp`.
pub(crate) fn file_name(reason: &str, unix: u64, pid: u32, tid: u32, seq: u32) -> String {
    format!("larp-{unix}-{pid}-{tid}-{seq}-{reason}.dmp")
}

/// Writes a dump of this process into the folder set by [`write_dumps_to`]
/// and returns its path, or `None` when not configured, busy, or failed.
///
/// # Safety
/// `exception` is null, or the pointers of an exception being dispatched on
/// this thread.
pub(crate) unsafe fn write(reason: &str, exception: *const EXCEPTION_POINTERS) -> Option<PathBuf> {
    let dir = DIR.get()?;
    // SAFETY: forwarded from the caller.
    unsafe { write_to(dir, reason, exception) }
}

/// Writes a panic dump if the per-process cap ([`MAX_PANIC_DUMPS`]) has not
/// been reached. Prevents repeating caught panics from stuttering or filling disk.
pub(crate) fn write_panic() -> Option<PathBuf> {
    if DIR.get().is_none() {
        return None;
    }
    let prev = PANIC_DUMPS.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
        (n < MAX_PANIC_DUMPS).then_some(n + 1)
    });
    if prev.is_err() {
        return None;
    }
    // SAFETY: no SEH exception; capture all threads at panic time.
    unsafe { write("panic", std::ptr::null()) }
}

/// Writes a dump of this process into `dir` using a non-blocking lock so an
/// exception handler never deadlocks against a concurrent hang dump.
///
/// # Safety
/// See [`write`].
pub(crate) unsafe fn write_to(
    dir: &Path,
    reason: &str,
    exception: *const EXCEPTION_POINTERS,
) -> Option<PathBuf> {
    use std::os::windows::io::AsRawHandle;

    let write_dump = load_mini_dump_write_dump()?;
    let _guard = DUMP_LOCK.try_lock().ok()?;

    std::fs::create_dir_all(dir).ok()?;
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // SAFETY: plain process/thread ID queries.
    let (pid, tid) = unsafe { (GetCurrentProcessId(), GetCurrentThreadId()) };
    let seq = DUMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(file_name(reason, unix, pid, tid, seq));
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .ok()?;
    let info = MINIDUMP_EXCEPTION_INFORMATION {
        ThreadId: tid,
        ExceptionPointers: exception.cast_mut(),
        ClientPointers: 0,
    };
    let info_ptr = if exception.is_null() {
        std::ptr::null()
    } else {
        &raw const info
    };
    // SAFETY: our own process, an open file handle, and `info` lives across the call.
    let ok = unsafe {
        write_dump(
            GetCurrentProcess(),
            pid,
            file.as_raw_handle(),
            dump_type(),
            info_ptr,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    drop(file);
    if ok == 0 {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    Some(path)
}

/// Tracks whether frame progress has stood still long enough for a hang dump.
pub(crate) struct Stall {
    after: Duration,
    last: u64,
    since: Instant,
    dumped: bool,
    dumps: u32,
}

impl Stall {
    pub(crate) fn new(after: Duration, now: Instant) -> Self {
        Self {
            after,
            last: 0,
            since: now,
            dumped: false,
            dumps: 0,
        }
    }

    /// Takes the progress counter's value at `now`; returns `true` once per
    /// stall of `after` (never before progress begins, nor after
    /// [`MAX_HANG_DUMPS`] dumps).
    pub(crate) fn tick(&mut self, progress: u64, now: Instant) -> bool {
        if progress != self.last {
            self.last = progress;
            self.since = now;
            self.dumped = false;
            return false;
        }
        if progress == 0
            || self.dumped
            || self.dumps >= MAX_HANG_DUMPS
            || now.duration_since(self.since) < self.after
        {
            return false;
        }
        self.dumped = true;
        self.dumps += 1;
        true
    }
}

/// Parses `LARP_STALL_S` identically to `larp-gpu::stall::parse_stall_s`:
/// integer seconds, 20 when unset or invalid, 0 disables.
pub(crate) fn hang_after(value: Option<&str>) -> Option<Duration> {
    let seconds = value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_HANG_SECS);
    (seconds > 0).then(|| Duration::from_secs(seconds))
}

/// Starts a background thread that writes a `hang` `.dmp` (and logs its path
/// in `crashes.log`) when `progress` (frames begun) stops advancing for
/// `LARP_STALL_S` seconds (20 s default; 0 disables).
pub fn watch_for_hangs(progress: fn() -> u64) {
    let Some(after) = hang_after(std::env::var("LARP_STALL_S").ok().as_deref()) else {
        return;
    };
    if DIR.get().is_none() || load_mini_dump_write_dump().is_none() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("larp-hang-dump".into())
        .spawn(move || {
            let mut stall = Stall::new(after, Instant::now());
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let frame = progress();
                if !stall.tick(frame, Instant::now()) {
                    continue;
                }
                // SAFETY: no exception; snapshot every thread as it is.
                let path = unsafe { write("hang", std::ptr::null()) };
                let text = match path {
                    Some(path) => format!(
                        "larp: no frame begun for {} s (still frame {frame}): minidump written to {}",
                        after.as_secs(),
                        path.display()
                    ),
                    None => format!(
                        "larp: no frame begun for {} s (still frame {frame}); minidump could not be written",
                        after.as_secs()
                    ),
                };
                tracing::warn!("{text}");
                crate::crash::log_crash(&text);
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "minidump: hang watch thread not started");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serializes tests that invoke `write_to` so `try_lock` does not race across parallel tests.
    static TEST_SERIAL: Mutex<()> = Mutex::new(());

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "larp-minidump-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    #[test]
    fn dump_flags_include_threads_data_and_handles_without_full_memory() {
        use windows_sys::Win32::System::Diagnostics::Debug::MiniDumpWithFullMemory;
        let flags = dump_type();
        assert_eq!(flags & MiniDumpWithFullMemory, 0);
        assert_ne!(flags & MiniDumpWithDataSegs, 0);
        assert_ne!(flags & MiniDumpWithHandleData, 0);
        assert_ne!(flags & MiniDumpWithThreadInfo, 0);
        assert_ne!(flags & MiniDumpWithFullMemoryInfo, 0);
    }

    #[test]
    fn hang_seconds_match_stall_parser_defaults_and_zero_off() {
        assert_eq!(hang_after(None), Some(Duration::from_secs(20)));
        assert_eq!(hang_after(Some(" 5 ")), Some(Duration::from_secs(5)));
        assert_eq!(hang_after(Some("0")), None);
        assert_eq!(hang_after(Some(" 0 ")), None);
        assert_eq!(hang_after(Some("-1")), Some(Duration::from_secs(20)));
        assert_eq!(hang_after(Some("0.5")), Some(Duration::from_secs(20)));
        assert_eq!(hang_after(Some("junk")), Some(Duration::from_secs(20)));
    }

    #[test]
    fn a_stall_dumps_once_after_its_time_and_again_after_progress() {
        let t0 = Instant::now();
        let s = |n| t0 + Duration::from_secs(n);
        let mut stall = Stall::new(Duration::from_secs(20), t0);
        assert!(!stall.tick(0, s(30)));
        assert!(!stall.tick(5, s(31)));
        assert!(!stall.tick(5, s(50)));
        assert!(stall.tick(5, s(51)));
        assert!(!stall.tick(5, s(80)), "once per stall");
        assert!(!stall.tick(6, s(81)));
        assert!(!stall.tick(6, s(100)));
        assert!(stall.tick(6, s(101)));
        assert!(!stall.tick(7, s(102)));
        assert!(stall.tick(7, s(122)));
        assert!(!stall.tick(8, s(123)));
        assert!(!stall.tick(8, s(200)));
    }

    #[test]
    fn write_dumps_to_refuses_directory_inside_repo() {
        let inside = Path::new(env!("CARGO_MANIFEST_DIR")).join("dumps-never-made");
        assert!(write_dumps_to(inside.clone()).is_err());
        assert!(!inside.exists());
    }

    #[test]
    fn a_dump_of_this_process_is_written_with_its_threads() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch_dir("threads");
        let blocked = std::sync::Arc::new(std::sync::Barrier::new(2));
        let other = blocked.clone();
        let waiter = std::thread::spawn(move || other.wait());
        // SAFETY: no exception.
        let path = unsafe { write_to(&dir, "test", std::ptr::null()) }.expect("dump written");
        blocked.wait();
        waiter.join().unwrap();
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with("-test.dmp")
        );
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..4], b"MDMP");
        let streams = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let at = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let types: Vec<u32> = (0..streams)
            .map(|i| {
                u32::from_le_bytes(bytes[at + 12 * i..at + 12 * i + 4].try_into().unwrap())
            })
            .collect();
        assert!(types.contains(&3), "missing ThreadListStream in {types:?}");
        assert!(types.contains(&4), "missing ModuleListStream in {types:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_dump_with_exception_pointers_includes_exception_stream() {
        use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
        use windows_sys::Win32::System::Diagnostics::Debug::{
            CONTEXT, EXCEPTION_RECORD, RtlCaptureContext,
        };

        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch_dir("exception");
        let mut ctx = crate::crash::Aligned16(unsafe { std::mem::zeroed::<CONTEXT>() });
        unsafe { RtlCaptureContext(&mut ctx.0) };
        let mut record: EXCEPTION_RECORD = unsafe { std::mem::zeroed() };
        record.ExceptionCode = EXCEPTION_ACCESS_VIOLATION;
        record.ExceptionAddress = ctx.0.Rip as *mut c_void;
        let ptrs = EXCEPTION_POINTERS {
            ExceptionRecord: &raw mut record,
            ContextRecord: &raw mut ctx.0,
        };
        // SAFETY: valid EXCEPTION_POINTERS for this thread.
        let path = unsafe { write_to(&dir, "crash-test", &raw const ptrs) }
            .expect("exception dump written");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..4], b"MDMP");
        let streams = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let at = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let types: Vec<u32> = (0..streams)
            .map(|i| {
                u32::from_le_bytes(bytes[at + 12 * i..at + 12 * i + 4].try_into().unwrap())
            })
            .collect();
        assert!(types.contains(&6), "missing ExceptionStream in {types:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn busy_dump_lock_returns_none_without_blocking() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch_dir("busy");
        let _held = DUMP_LOCK.lock().unwrap();
        // SAFETY: no exception; must return None immediately rather than deadlock.
        let res = unsafe { write_to(&dir, "busy", std::ptr::null()) };
        assert!(res.is_none());
        drop(_held);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
