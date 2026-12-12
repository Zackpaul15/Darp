//! Last session: how the game the launcher started went.
//!
//! Only the process this launcher started is looked at. Its id comes from the spawn
//! ([`run_child_then`]), and a minidump belongs to it only when its name carries that id: other
//! builds and sessions write dumps into the same logs folder, so a time window alone could
//! attach another run's dump. Windows reuses process ids, so the dump must also have been
//! written during this session.
//!
//! The runtime keeps running after two kinds of dump: its hang watchdog writes a `hang` dump
//! for a stall, and its panic hook writes a `panic` dump for every panic, caught ones
//! included. Followed by a clean exit, those are a stall and an error it recovered from, not
//! a crash. Only a `crash` dump (or any reason it does not know), or a non-zero exit code, is
//! a bad end.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How the started process ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
    /// Exit code 0.
    Clean,
    /// Any other exit code; -1 when there was none.
    Code(i32),
    /// It never ran; the text is the spawn error.
    FailedToStart(String),
}

/// A minidump written by the started process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dump {
    pub path: PathBuf,
    /// The unix time (seconds) in its name: when it was written.
    pub unix: u64,
    /// Written by the hang watchdog (reason `hang`): a stall, not a crash.
    pub hang: bool,
    /// Written by the panic hook (reason `panic`), also for a panic that was caught.
    pub panic: bool,
}

impl Dump {
    /// Neither `hang` nor `panic`: reason `crash`, or one Darp does not know.
    pub fn is_crash(&self) -> bool {
        !self.hang && !self.panic
    }
}

/// What the Last session card shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub played: Duration,
    pub exit: Exit,
    /// Lines with ` ERROR ` in the play log; `None` = "Log unavailable".
    pub errors: Option<usize>,
    /// Hang dumps the started process wrote during the session.
    pub stalls: usize,
    /// Panic dumps it wrote during the session.
    pub recovered: usize,
    /// The dump that shows the crash: its newest crash dump; with a non-zero exit and no
    /// crash dump, its newest panic dump. `None` with no such dump.
    pub crash: Option<PathBuf>,
    /// The play log, when it could be read.
    pub log: Option<PathBuf>,
    /// The backup line, when a backup was made.
    pub backup: Option<String>,
}

/// The colour of the headline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Warn,
    Bad,
}

/// The dumps in `logs_dir` written by process `pid`, oldest first (by the time, then the
/// sequence number, in the name).
///
/// A dump is a file named `larp-{unix}-{pid}-{tid}-{seq}-{reason}.dmp`, as the runtime's
/// `larp-loader` names it; reason `hang` is a stall, `panic` a panic (perhaps caught), any
/// other reason a crash. A name that
/// does not parse, a folder, or a folder that cannot be read is skipped.
pub fn dumps_for_pid(logs_dir: &Path, pid: u32) -> Vec<Dump> {
    let Ok(entries) = fs::read_dir(logs_dir) else {
        return Vec::new();
    };
    let mut found: Vec<((u64, u32), Dump)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let file_name = e.file_name();
            let name = parse_dump_name(file_name.to_str()?)?;
            (name.pid == pid).then(|| {
                let dump = Dump {
                    path: e.path(),
                    unix: name.unix,
                    hang: name.reason == "hang",
                    panic: name.reason == "panic",
                };
                ((name.unix, name.seq), dump)
            })
        })
        .collect();
    found.sort_by_key(|(key, _)| *key);
    found.into_iter().map(|(_, dump)| dump).collect()
}

/// The fields of a dump's file name.
struct DumpName<'a> {
    unix: u64,
    pid: u32,
    seq: u32,
    reason: &'a str,
}

/// `larp-{unix}-{pid}-{tid}-{seq}-{reason}.dmp`; the reason may itself hold `-`. Numbers
/// are plain decimal digits only.
fn parse_dump_name(name: &str) -> Option<DumpName<'_>> {
    let rest = name.strip_prefix("larp-")?.strip_suffix(".dmp")?;
    let mut parts = rest.splitn(5, '-');
    let unix = number(parts.next()?)?;
    let pid = number(parts.next()?)?;
    let _tid: u32 = number(parts.next()?)?;
    let seq = number(parts.next()?)?;
    let reason = parts.next().filter(|r| !r.is_empty())?;
    Some(DumpName {
        unix,
        pid,
        seq,
        reason,
    })
}

/// Whether `path` names a dump the panic hook wrote (reason `panic`): with a bad exit,
/// [`Summary::crash`] may be one, and as the runtime writes two at most it may not be
/// the panic that ended the run.
pub fn is_panic_dump(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(parse_dump_name)
        .is_some_and(|name| name.reason == "panic")
}

fn number<T: std::str::FromStr>(text: &str) -> Option<T> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Lines of `log_text` containing ` ERROR ` once ANSI CSI sequences are removed.
pub fn count_errors(log_text: &str) -> usize {
    strip_csi(log_text)
        .lines()
        .filter(|line| line.contains(" ERROR "))
        .count()
}

/// `log_text` without CSI sequences: `ESC [`, parameter and intermediate bytes
/// (0x20-0x3F), and one final byte (0x40-0x7E). A sequence broken by any other character
/// ends there, and that character is kept, so a line break is never swallowed.
fn strip_csi(log_text: &str) -> String {
    let mut out = String::with_capacity(log_text.len());
    let mut chars = log_text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' || chars.peek() != Some(&'[') {
            out.push(c);
            continue;
        }
        chars.next();
        while let Some(&n) = chars.peek() {
            match n {
                ' '..='?' => {
                    chars.next();
                }
                '@'..='~' => {
                    chars.next();
                    break;
                }
                _ => break,
            }
        }
    }
    out
}

/// The summary of one run of process `pid`.
///
/// The error count comes from `log` when it is given and can be read (`None` otherwise, and
/// then `log` is not kept either). Stalls, recovered errors and the crash come from `pid`'s
/// own dumps written during the session: a dump counts only when the unix time in its name
/// is at least now - `played` - 5 s (whole seconds, rounded down), so an old dump of an
/// earlier process that had the same id is not attached. No dumps are looked for when the
/// process never started, or `pid` is 0 (no process has id 0 but the idle process, so 0
/// stands for "not known").
pub fn summarize(
    logs_dir: &Path,
    log: Option<&Path>,
    pid: u32,
    exit: Exit,
    played: Duration,
    backup: Option<String>,
) -> Summary {
    // A clock before 1970 cuts nothing off.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    summarize_at(logs_dir, log, pid, exit, played, backup, now)
}

/// How long before the start of the session a dump still counts: the spawn and the clock
/// reads are not at the same instant, and a name's time is rounded down to the second.
const START_SLACK: Duration = Duration::from_secs(5);

/// [`summarize`] at `now` (time since the unix epoch).
fn summarize_at(
    logs_dir: &Path,
    log: Option<&Path>,
    pid: u32,
    exit: Exit,
    played: Duration,
    backup: Option<String>,
    now: Duration,
) -> Summary {
    let read = log.and_then(|path| fs::read(path).ok().map(|bytes| (path, bytes)));
    let errors = read
        .as_ref()
        .map(|(_, bytes)| count_errors(&String::from_utf8_lossy(bytes)));
    let log = read.map(|(path, _)| path.to_path_buf());

    let started = pid != 0 && !matches!(exit, Exit::FailedToStart(_));
    let since = now
        .saturating_sub(played)
        .saturating_sub(START_SLACK)
        .as_secs();
    let dumps: Vec<Dump> = if started {
        dumps_for_pid(logs_dir, pid)
            .into_iter()
            .filter(|d| d.unix >= since)
            .collect()
    } else {
        Vec::new()
    };
    let stalls = dumps.iter().filter(|d| d.hang).count();
    let recovered = dumps.iter().filter(|d| d.panic).count();
    // Oldest first, so the last match is the newest.
    let newest = |keep: fn(&Dump) -> bool| dumps.iter().rev().find(|d| keep(d));
    let crash = newest(Dump::is_crash)
        .or_else(|| {
            matches!(exit, Exit::Code(_))
                .then(|| newest(|d| d.panic))
                .flatten()
        })
        .map(|d| d.path.clone());

    Summary {
        played,
        exit,
        errors,
        stalls,
        recovered,
        crash,
        log,
        backup,
    }
}

/// Hang dumps the runtime writes per process at most (`larp-loader` `MAX_HANG_DUMPS`).
const HANG_DUMP_CAP: usize = 3;
/// Panic dumps it writes per process at most (`larp-loader` `MAX_PANIC_DUMPS`).
const PANIC_DUMP_CAP: usize = 2;

/// `n` dumps as the headline counts them: at the runtime's cap there may have been more,
/// so `3+`.
fn dump_count(n: usize, cap: usize) -> String {
    if n >= cap {
        format!("{cap}+")
    } else {
        n.to_string()
    }
}

/// The card's headline and its colour. A crash dump means "Crashed" whatever the exit
/// code was; after a clean exit, stalls and recovered errors make it a warning. Counts at
/// the runtime's caps read `3+` (stalls) and `2+` (errors).
pub fn headline(s: &Summary) -> (Tone, String) {
    let (stalls, errors) = (
        dump_count(s.stalls, HANG_DUMP_CAP),
        dump_count(s.recovered, PANIC_DUMP_CAP),
    );
    match &s.exit {
        Exit::FailedToStart(e) => (Tone::Bad, format!("Could not start: {e}")),
        _ if s.crash.is_some() => (Tone::Bad, "Crashed".to_string()),
        Exit::Code(n) => (Tone::Bad, format!("Closed with code {n}")),
        Exit::Clean => match (s.stalls, s.recovered) {
            (0, 0) => (Tone::Good, "Closed normally".to_string()),
            (_, 0) => (
                Tone::Warn,
                format!("Stalled and recovered ({stalls}), then closed normally"),
            ),
            (0, _) => (
                Tone::Warn,
                format!("Recovered from an error ({errors}), then closed normally"),
            ),
            (_, _) => (
                Tone::Warn,
                format!(
                    "Stalled ({stalls}) and recovered from an error ({errors}), then closed normally"
                ),
            ),
        },
    }
}

/// Starts `cmd` and waits for it: its process id, how it ended, and how long it ran
/// (wall time from just before the start). A start that fails gives no id and
/// [`Exit::FailedToStart`]; exit code 0 is [`Exit::Clean`]; a failed wait or no exit code
/// gives `Exit::Code(-1)`.
///
/// `spawned` is called with the process id once it started and before the wait (not at
/// all when it did not start).
pub fn run_child_then(
    cmd: &mut Command,
    spawned: impl FnOnce(u32),
) -> (Option<u32>, Exit, Duration) {
    let start = Instant::now();
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => return (None, Exit::FailedToStart(e.to_string()), start.elapsed()),
    };
    let pid = child.id();
    spawned(pid);
    let exit = match child.wait().ok().and_then(|status| status.code()) {
        Some(0) => Exit::Clean,
        Some(n) => Exit::Code(n),
        None => Exit::Code(-1),
    };
    (Some(pid), exit, start.elapsed())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "darp-launcher-session-{tag}-{}",
            std::process::id()
        ));
        if dir.exists() {
            fs::remove_dir_all(&dir).unwrap();
        }
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, b"MDMP").unwrap();
        path
    }

    fn now_unix() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    /// A dump of `pid` written `ago` seconds before now.
    fn dump(dir: &Path, ago: u64, pid: u32, seq: u32, reason: &str) -> PathBuf {
        let unix = now_unix() - ago;
        touch(dir, &format!("larp-{unix}-{pid}-100-{seq}-{reason}.dmp"))
    }

    /// [`summarize`] with no log or backup, after a 10-minute session.
    fn after(dir: &Path, pid: u32, exit: Exit) -> Summary {
        summarize(dir, None, pid, exit, Duration::from_secs(600), None)
    }

    fn summary(exit: Exit, stalls: usize, recovered: usize, crash: Option<PathBuf>) -> Summary {
        Summary {
            played: Duration::from_secs(60),
            exit,
            errors: Some(0),
            stalls,
            recovered,
            crash,
            log: None,
            backup: None,
        }
    }

    #[test]
    fn count_errors_strips_ansi() {
        assert_eq!(
            count_errors("\x1b[31m2026 ERROR larp_gpu::host: x\x1b[0m\nINFO y\n"),
            1
        );
        // tracing's coloured layout: the level is wrapped in its own colour codes.
        let coloured = "\x1b[2m2026-12-12T10:00:00Z\x1b[0m \x1b[31mERROR\x1b[0m \x1b[2mlarp_gpu::host\x1b[0m: a\r\n\
                        \x1b[2m2026-12-12T10:00:01Z\x1b[0m \x1b[32m INFO\x1b[0m larp: b\r\n\
                        2026-12-12T10:00:02Z ERROR larp_hle: c";
        assert_eq!(count_errors(coloured), 2);
        // Not the level: no spaces around it, or another word.
        assert_eq!(count_errors("ERRORS here\nan_ERROR_x\nTERROR y\n"), 0);
        assert_eq!(count_errors(""), 0);
        // A broken sequence does not swallow the line break after it.
        assert_eq!(count_errors("a \x1b[3\n2026 ERROR x\n"), 1);
    }

    #[test]
    fn dumps_match_only_this_pid() {
        let dir = scratch("pid");
        let hang = touch(&dir, "larp-1765500000-9428-100-0-hang.dmp");
        let panic = touch(&dir, "larp-1765500050-9428-100-1-panic.dmp");
        let crash = touch(&dir, "larp-1765500100-9428-101-2-crash.dmp");
        let test = touch(&dir, "larp-1765500200-9428-102-3-crash-test.dmp");
        touch(&dir, "larp-1765500000-1234-100-0-crash.dmp");
        touch(&dir, "larp-1765500000-94280-100-0-crash.dmp");
        touch(&dir, "larp-1765500000-19428-100-0-crash.dmp");
        // Names that do not parse.
        for name in [
            "larp-x-9428-100-0-crash.dmp",
            "larp-1765500000-9428-100-0-.dmp",
            "larp-1765500000-9428-100-crash.dmp",
            "larp-1765500000-9428-t-0-crash.dmp",
            "larp-1765500000-9428-100-s-crash.dmp",
            "larp-1765500000-+9428-100-0-crash.dmp",
            "larp-1765500000-9428-100-0-crash.dmp.tmp",
            "darp-1765500000-9428-100-0-crash.dmp",
            "play-1765500000.log",
        ] {
            touch(&dir, name);
        }
        // A folder named like a dump is not a dump.
        fs::create_dir(dir.join("larp-1765500300-9428-103-3-crash.dmp")).unwrap();

        let d = |path: PathBuf, unix: u64, hang: bool, panic: bool| Dump {
            path,
            unix,
            hang,
            panic,
        };
        assert_eq!(
            dumps_for_pid(&dir, 9428),
            vec![
                d(hang, 1765500000, true, false),
                d(panic, 1765500050, false, true),
                d(crash, 1765500100, false, false),
                d(test, 1765500200, false, false),
            ]
        );
        assert_eq!(dumps_for_pid(&dir, 1234).len(), 1);
        assert!(dumps_for_pid(&dir, 5).is_empty());
        assert!(dumps_for_pid(&dir.join("missing"), 9428).is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dumps_are_ordered_by_time_then_sequence() {
        let dir = scratch("order");
        let c = touch(&dir, "larp-200-7-1-10-crash.dmp");
        let a = touch(&dir, "larp-100-7-1-0-hang.dmp");
        let b = touch(&dir, "larp-200-7-1-2-hang.dmp");
        let paths: Vec<_> = dumps_for_pid(&dir, 7).into_iter().map(|d| d.path).collect();
        assert_eq!(paths, vec![a, b, c]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hang_then_clean_is_stalled_and_recovered() {
        let dir = scratch("hang");
        dump(&dir, 300, 9428, 0, "hang");
        dump(&dir, 250, 1234, 0, "crash");
        let s = after(&dir, 9428, Exit::Clean);
        assert_eq!((s.stalls, s.recovered, s.crash.clone()), (1, 0, None));
        assert_eq!(
            headline(&s),
            (
                Tone::Warn,
                "Stalled and recovered (1), then closed normally".to_string()
            )
        );

        dump(&dir, 200, 9428, 1, "hang");
        let s = after(&dir, 9428, Exit::Clean);
        assert_eq!(s.stalls, 2);
        assert_eq!(
            headline(&s).1,
            "Stalled and recovered (2), then closed normally"
        );

        // Nothing of this process: closed normally.
        let s = after(&dir, 5555, Exit::Clean);
        assert_eq!((s.stalls, s.recovered, s.crash.clone()), (0, 0, None));
        assert_eq!(headline(&s), (Tone::Good, "Closed normally".to_string()));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn caught_panic_then_clean_is_recovered() {
        let dir = scratch("panic");
        dump(&dir, 300, 9428, 0, "panic");
        let s = after(&dir, 9428, Exit::Clean);
        assert_eq!((s.stalls, s.recovered, s.crash.clone()), (0, 1, None));
        assert_eq!(
            headline(&s),
            (
                Tone::Warn,
                "Recovered from an error (1), then closed normally".to_string()
            )
        );

        dump(&dir, 200, 9428, 1, "panic");
        dump(&dir, 100, 9428, 2, "hang");
        let s = after(&dir, 9428, Exit::Clean);
        assert_eq!((s.stalls, s.recovered, s.crash.clone()), (1, 2, None));
        assert_eq!(
            headline(&s),
            (
                Tone::Warn,
                "Stalled (1) and recovered from an error (2+), then closed normally".to_string()
            )
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn crash_dump_is_bad() {
        let dir = scratch("crash");
        dump(&dir, 300, 9428, 0, "hang");
        let crash = dump(&dir, 200, 9428, 1, "crash");
        // A panic dump newer than the crash dump does not replace it.
        dump(&dir, 100, 9428, 2, "panic");
        // Exit code 0 and a crash dump: still a crash.
        let s = after(&dir, 9428, Exit::Clean);
        assert_eq!((s.stalls, s.recovered), (1, 1));
        assert_eq!(s.crash, Some(crash.clone()));
        assert_eq!(headline(&s), (Tone::Bad, "Crashed".to_string()));
        // A crash dump wins over the code.
        let s = after(&dir, 9428, Exit::Code(-1073741819));
        assert_eq!(s.crash, Some(crash.clone()));
        assert_eq!(headline(&s), (Tone::Bad, "Crashed".to_string()));
        // Of two crash dumps, the newest.
        let newest = dump(&dir, 50, 9428, 3, "crash");
        assert_eq!(after(&dir, 9428, Exit::Clean).crash, Some(newest));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unknown_reason_is_a_crash() {
        let dir = scratch("unknown");
        let busy = dump(&dir, 100, 9428, 0, "busy");
        let s = after(&dir, 9428, Exit::Clean);
        assert_eq!((s.stalls, s.recovered), (0, 0));
        assert_eq!(s.crash, Some(busy));
        assert_eq!(headline(&s), (Tone::Bad, "Crashed".to_string()));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_bad_exit_points_at_its_crash_dump_then_its_panic_dump() {
        let dir = scratch("badexit");
        // No dump, or hang dumps only: the code.
        let s = after(&dir, 9428, Exit::Code(3));
        assert_eq!(s.crash, None);
        assert_eq!(headline(&s), (Tone::Bad, "Closed with code 3".to_string()));
        dump(&dir, 400, 9428, 0, "hang");
        let s = after(&dir, 9428, Exit::Code(3));
        assert_eq!((s.stalls, s.crash.clone()), (1, None));
        assert_eq!(headline(&s), (Tone::Bad, "Closed with code 3".to_string()));
        // Panic dumps only: the newest one, and "Crashed".
        dump(&dir, 300, 9428, 1, "panic");
        let panic = dump(&dir, 250, 9428, 2, "panic");
        let s = after(&dir, 9428, Exit::Code(3));
        assert_eq!((s.recovered, s.crash.clone()), (2, Some(panic.clone())));
        assert_eq!(headline(&s), (Tone::Bad, "Crashed".to_string()));
        // The same dumps with a clean exit: recovered, no crash.
        let s = after(&dir, 9428, Exit::Clean);
        assert_eq!(s.crash, None);
        assert_eq!(headline(&s).0, Tone::Warn);
        // A crash dump wins over a newer panic dump.
        let crash = dump(&dir, 280, 9428, 3, "crash");
        let s = after(&dir, 9428, Exit::Code(3));
        assert_eq!(s.crash, Some(crash));
        assert_eq!(headline(&s), (Tone::Bad, "Crashed".to_string()));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_old_dump_with_a_reused_pid_is_ignored() {
        let dir = scratch("reused");
        // Same pid, written long before this 10-minute session began.
        dump(&dir, 10_000, 9428, 0, "crash");
        dump(&dir, 9_000, 9428, 1, "hang");
        dump(&dir, 8_000, 9428, 2, "panic");
        let s = after(&dir, 9428, Exit::Clean);
        assert_eq!((s.stalls, s.recovered, s.crash.clone()), (0, 0, None));
        assert_eq!(headline(&s), (Tone::Good, "Closed normally".to_string()));
        assert_eq!(
            headline(&after(&dir, 9428, Exit::Code(3))).1,
            "Closed with code 3"
        );
        // Same pid, within the session: used.
        let crash = dump(&dir, 300, 9428, 0, "crash");
        let s = after(&dir, 9428, Exit::Clean);
        assert_eq!(
            (s.stalls, s.recovered, s.crash.clone()),
            (0, 0, Some(crash))
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_session_starts_five_seconds_before_now_minus_played() {
        let dir = scratch("edge");
        // Now 10_000 s, played 100 s: dumps from 9_895 on count.
        touch(&dir, "larp-9894-9428-100-0-crash.dmp");
        let at = |exit| {
            summarize_at(
                &dir,
                None,
                9428,
                exit,
                Duration::from_secs(100),
                None,
                Duration::from_millis(10_000_900),
            )
        };
        assert_eq!(at(Exit::Clean).crash, None);
        touch(&dir, "larp-9895-9428-100-1-hang.dmp");
        let s = at(Exit::Clean);
        assert_eq!((s.stalls, s.crash), (1, None));
        // A clock before 1970, or a session longer than the clock: nothing is cut off.
        let s = summarize_at(
            &dir,
            None,
            9428,
            Exit::Clean,
            Duration::from_secs(20_000),
            None,
            Duration::from_secs(10_000),
        );
        assert_eq!((s.stalls, s.crash.is_some()), (1, true));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_log_is_unavailable() {
        let dir = scratch("log");
        let s = summarize(&dir, None, 9428, Exit::Clean, Duration::from_secs(1), None);
        assert_eq!((s.errors, s.log), (None, None));

        let missing = dir.join("play-1.log");
        let s = summarize(
            &dir,
            Some(&missing),
            9428,
            Exit::Clean,
            Duration::from_secs(1),
            None,
        );
        assert_eq!((s.errors, s.log), (None, None));

        let log = dir.join("play-2.log");
        fs::write(
            &log,
            b"\x1b[31m2026 ERROR a\x1b[0m\n2026  INFO b\n2026 ERROR \xff c\n",
        )
        .unwrap();
        let s = summarize(
            &dir,
            Some(&log),
            9428,
            Exit::Clean,
            Duration::from_secs(1),
            Some("Backed up".into()),
        );
        assert_eq!(s.errors, Some(2));
        assert_eq!(s.log, Some(log));
        assert_eq!(s.played, Duration::from_secs(1));
        assert_eq!(s.backup.as_deref(), Some("Backed up"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_process_means_no_dumps() {
        let dir = scratch("nopid");
        dump(&dir, 10, 0, 0, "crash");
        let s = after(&dir, 0, Exit::Clean);
        assert_eq!(s.crash, None);
        let failed = Exit::FailedToStart("not found".into());
        dump(&dir, 10, 77, 0, "crash");
        dump(&dir, 10, 77, 1, "panic");
        let s = after(&dir, 77, failed);
        assert_eq!((s.stalls, s.recovered, s.crash.clone()), (0, 0, None));
        assert_eq!(
            headline(&s),
            (Tone::Bad, "Could not start: not found".to_string())
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn headlines() {
        let cases = [
            (
                summary(Exit::Clean, 0, 0, None),
                Tone::Good,
                "Closed normally",
            ),
            (
                summary(Exit::Clean, 3, 0, None),
                Tone::Warn,
                "Stalled and recovered (3+), then closed normally",
            ),
            (
                summary(Exit::Clean, 0, 2, None),
                Tone::Warn,
                "Recovered from an error (2+), then closed normally",
            ),
            (
                summary(Exit::Clean, 3, 2, None),
                Tone::Warn,
                "Stalled (3+) and recovered from an error (2+), then closed normally",
            ),
            (
                summary(Exit::Code(3), 0, 0, None),
                Tone::Bad,
                "Closed with code 3",
            ),
            (
                summary(Exit::Code(3), 2, 1, None),
                Tone::Bad,
                "Closed with code 3",
            ),
            (
                summary(Exit::Clean, 0, 0, Some(PathBuf::from("x.dmp"))),
                Tone::Bad,
                "Crashed",
            ),
            (
                summary(Exit::Code(3), 1, 1, Some(PathBuf::from("x.dmp"))),
                Tone::Bad,
                "Crashed",
            ),
            (
                summary(Exit::FailedToStart("e".into()), 0, 0, None),
                Tone::Bad,
                "Could not start: e",
            ),
        ];
        for (s, tone, text) in cases {
            assert_eq!(headline(&s), (tone, text.to_string()), "{s:?}");
        }
    }

    #[test]
    fn run_child_reports_pid_and_code() {
        let (pid, exit, _) = run_child_then(Command::new("cmd").args(["/c", "exit 3"]), |_| {});
        assert!(pid.is_some());
        assert_eq!(exit, Exit::Code(3));
        let (pid, exit, played) =
            run_child_then(Command::new("cmd").args(["/c", "exit 0"]), |_| {});
        assert!(pid.is_some_and(|p| p != 0));
        assert_eq!(exit, Exit::Clean);
        assert!(played < Duration::from_secs(60));
    }

    #[test]
    fn run_child_reports_failure_to_start() {
        let dir = scratch("nostart");
        let (pid, exit, _) =
            run_child_then(&mut Command::new(dir.join("no-such-program.exe")), |_| {});
        assert_eq!(pid, None);
        assert!(
            matches!(exit, Exit::FailedToStart(ref e) if !e.is_empty()),
            "{exit:?}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn counts_at_the_runtime_caps_read_as_lower_bounds() {
        // The runtime writes at most 3 hang dumps and 2 panic dumps per process.
        let line = |stalls, recovered| headline(&summary(Exit::Clean, stalls, recovered, None)).1;
        assert_eq!(
            line(2, 0),
            "Stalled and recovered (2), then closed normally"
        );
        assert_eq!(
            line(3, 0),
            "Stalled and recovered (3+), then closed normally"
        );
        assert_eq!(
            line(0, 1),
            "Recovered from an error (1), then closed normally"
        );
        assert_eq!(
            line(0, 2),
            "Recovered from an error (2+), then closed normally"
        );
        assert_eq!(
            line(3, 2),
            "Stalled (3+) and recovered from an error (2+), then closed normally"
        );
        assert_eq!(
            line(2, 1),
            "Stalled (2) and recovered from an error (1), then closed normally"
        );
    }

    #[test]
    fn a_panic_dump_is_told_from_a_crash_dump_by_its_name() {
        assert!(is_panic_dump(Path::new(
            r"logs\larp-1765500000-9428-100-1-panic.dmp"
        )));
        assert!(!is_panic_dump(Path::new(
            "larp-1765500000-9428-100-1-crash.dmp"
        )));
        assert!(!is_panic_dump(Path::new(
            "larp-1765500000-9428-100-1-hang.dmp"
        )));
        assert!(!is_panic_dump(Path::new("larp-x-9428-100-1-panic.dmp")));
        assert!(!is_panic_dump(Path::new("")));
    }

    #[test]
    fn run_child_then_tells_the_spawn_before_the_wait() {
        let seen = std::cell::Cell::new(None);
        let (pid, exit, _) = run_child_then(Command::new("cmd").args(["/c", "exit 4"]), |id| {
            seen.set(Some(id))
        });
        assert_eq!(exit, Exit::Code(4));
        assert_eq!(seen.get(), pid);
        // No start, no call.
        let seen = std::cell::Cell::new(false);
        let dir = scratch("nospawn");
        let (pid, _, _) = run_child_then(&mut Command::new(dir.join("missing.exe")), |_| {
            seen.set(true)
        });
        assert_eq!((pid, seen.get()), (None, false));
        fs::remove_dir_all(&dir).unwrap();
    }
}
