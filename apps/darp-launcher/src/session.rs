//! Last session: how the game the launcher started went.
//!
//! Only the process this launcher started is looked at. Its id comes from the spawn
//! ([`run_child`]), and a minidump belongs to it only when its name carries that id: other
//! builds and sessions write dumps into the same logs folder, so a time window could attach
//! another run's dump. The runtime's hang watchdog can write a `hang` dump and keep running,
//! so a hang dump followed by a clean exit is a stall it recovered from, not a crash.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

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
    /// Written by the hang watchdog (reason `hang`): a stall, not a crash.
    pub hang: bool,
}

/// What the Last session card shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub played: Duration,
    pub exit: Exit,
    /// Lines with ` ERROR ` in the play log; `None` = "Log unavailable".
    pub errors: Option<usize>,
    /// Hang dumps the started process wrote.
    pub stalls: usize,
    /// Its newest dump that is not a hang dump.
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
/// `larp-loader` names it; reason `hang` is a stall, any other reason a crash. A name that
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
                    hang: name.reason == "hang",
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
/// then `log` is not kept either). Stalls and the crash come from `pid`'s own dumps; none
/// are looked for when the process never started, or `pid` is 0 (no process has id 0 but
/// the idle process, so 0 stands for "not known").
pub fn summarize(
    logs_dir: &Path,
    log: Option<&Path>,
    pid: u32,
    exit: Exit,
    played: Duration,
    backup: Option<String>,
) -> Summary {
    let read = log.and_then(|path| fs::read(path).ok().map(|bytes| (path, bytes)));
    let errors = read
        .as_ref()
        .map(|(_, bytes)| count_errors(&String::from_utf8_lossy(bytes)));
    let log = read.map(|(path, _)| path.to_path_buf());

    let started = pid != 0 && !matches!(exit, Exit::FailedToStart(_));
    let dumps = if started {
        dumps_for_pid(logs_dir, pid)
    } else {
        Vec::new()
    };
    let stalls = dumps.iter().filter(|d| d.hang).count();
    let crash = dumps.into_iter().rev().find(|d| !d.hang).map(|d| d.path);

    Summary {
        played,
        exit,
        errors,
        stalls,
        crash,
        log,
        backup,
    }
}

/// The card's headline and its colour. A crash dump means "Crashed" whatever the exit
/// code was.
pub fn headline(s: &Summary) -> (Tone, String) {
    match &s.exit {
        Exit::FailedToStart(e) => (Tone::Bad, format!("Could not start: {e}")),
        _ if s.crash.is_some() => (Tone::Bad, "Crashed".to_string()),
        Exit::Code(n) => (Tone::Bad, format!("Closed with code {n}")),
        Exit::Clean if s.stalls == 0 => (Tone::Good, "Closed normally".to_string()),
        Exit::Clean => (
            Tone::Warn,
            format!("Stalled and recovered ({}), then closed normally", s.stalls),
        ),
    }
}

/// Starts `cmd` and waits for it: its process id, how it ended, and how long it ran
/// (wall time from just before the start). A start that fails gives no id and
/// [`Exit::FailedToStart`]; exit code 0 is [`Exit::Clean`]; a failed wait or no exit code
/// gives `Exit::Code(-1)`.
pub fn run_child(cmd: &mut Command) -> (Option<u32>, Exit, Duration) {
    let start = Instant::now();
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => return (None, Exit::FailedToStart(e.to_string()), start.elapsed()),
    };
    let pid = child.id();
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

    fn summary(exit: Exit, stalls: usize, crash: Option<PathBuf>) -> Summary {
        Summary {
            played: Duration::from_secs(60),
            exit,
            errors: Some(0),
            stalls,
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
        let crash = touch(&dir, "larp-1765500100-9428-101-1-crash.dmp");
        let test = touch(&dir, "larp-1765500200-9428-102-2-crash-test.dmp");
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

        let got = dumps_for_pid(&dir, 9428);
        assert_eq!(
            got,
            vec![
                Dump {
                    path: hang,
                    hang: true
                },
                Dump {
                    path: crash,
                    hang: false
                },
                Dump {
                    path: test,
                    hang: false
                },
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
        touch(&dir, "larp-1765500000-9428-100-0-hang.dmp");
        touch(&dir, "larp-1765500050-1234-100-0-crash.dmp");
        let s = summarize(
            &dir,
            None,
            9428,
            Exit::Clean,
            Duration::from_secs(600),
            None,
        );
        assert_eq!(s.stalls, 1);
        assert_eq!(s.crash, None);
        assert_eq!(
            headline(&s),
            (
                Tone::Warn,
                "Stalled and recovered (1), then closed normally".to_string()
            )
        );

        touch(&dir, "larp-1765500100-9428-100-1-hang.dmp");
        let s = summarize(
            &dir,
            None,
            9428,
            Exit::Clean,
            Duration::from_secs(600),
            None,
        );
        assert_eq!(s.stalls, 2);
        assert_eq!(
            headline(&s).1,
            "Stalled and recovered (2), then closed normally"
        );

        // Nothing of this process: closed normally.
        let s = summarize(
            &dir,
            None,
            5555,
            Exit::Clean,
            Duration::from_secs(600),
            None,
        );
        assert_eq!((s.stalls, s.crash.clone()), (0, None));
        assert_eq!(headline(&s), (Tone::Good, "Closed normally".to_string()));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn crash_dump_is_bad() {
        let dir = scratch("crash");
        touch(&dir, "larp-1765500000-9428-100-0-hang.dmp");
        touch(&dir, "larp-1765500100-9428-100-1-panic.dmp");
        let newest = touch(&dir, "larp-1765500100-9428-100-2-crash.dmp");
        // Exit code 0 and a crash dump: still a crash.
        let s = summarize(&dir, None, 9428, Exit::Clean, Duration::from_secs(5), None);
        assert_eq!(s.stalls, 1);
        assert_eq!(s.crash, Some(newest.clone()));
        assert_eq!(headline(&s), (Tone::Bad, "Crashed".to_string()));
        // A crash dump wins over the code.
        let s = summarize(
            &dir,
            None,
            9428,
            Exit::Code(-1073741819),
            Duration::from_secs(5),
            None,
        );
        assert_eq!(s.crash, Some(newest));
        assert_eq!(headline(&s), (Tone::Bad, "Crashed".to_string()));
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
        touch(&dir, "larp-1765500000-0-100-0-crash.dmp");
        let s = summarize(&dir, None, 0, Exit::Clean, Duration::ZERO, None);
        assert_eq!(s.crash, None);
        let failed = Exit::FailedToStart("not found".into());
        touch(&dir, "larp-1765500000-77-100-0-crash.dmp");
        let s = summarize(&dir, None, 77, failed.clone(), Duration::ZERO, None);
        assert_eq!((s.stalls, s.crash.clone()), (0, None));
        assert_eq!(
            headline(&s),
            (Tone::Bad, "Could not start: not found".to_string())
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn headlines() {
        assert_eq!(
            headline(&summary(Exit::Clean, 0, None)),
            (Tone::Good, "Closed normally".into())
        );
        assert_eq!(
            headline(&summary(Exit::Clean, 3, None)),
            (
                Tone::Warn,
                "Stalled and recovered (3), then closed normally".into()
            )
        );
        assert_eq!(
            headline(&summary(Exit::Code(3), 0, None)),
            (Tone::Bad, "Closed with code 3".into())
        );
        assert_eq!(
            headline(&summary(Exit::Code(3), 2, None)),
            (Tone::Bad, "Closed with code 3".into())
        );
        assert_eq!(
            headline(&summary(Exit::Clean, 0, Some(PathBuf::from("x.dmp")))),
            (Tone::Bad, "Crashed".into())
        );
        assert_eq!(
            headline(&summary(Exit::FailedToStart("e".into()), 0, None)),
            (Tone::Bad, "Could not start: e".into())
        );
    }

    #[test]
    fn run_child_reports_pid_and_code() {
        let (pid, exit, _) = run_child(Command::new("cmd").args(["/c", "exit 3"]));
        assert!(pid.is_some());
        assert_eq!(exit, Exit::Code(3));
        let (pid, exit, played) = run_child(Command::new("cmd").args(["/c", "exit 0"]));
        assert!(pid.is_some_and(|p| p != 0));
        assert_eq!(exit, Exit::Clean);
        assert!(played < Duration::from_secs(60));
    }

    #[test]
    fn run_child_reports_failure_to_start() {
        let dir = scratch("nostart");
        let (pid, exit, _) = run_child(&mut Command::new(dir.join("no-such-program.exe")));
        assert_eq!(pid, None);
        assert!(
            matches!(exit, Exit::FailedToStart(ref e) if !e.is_empty()),
            "{exit:?}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
