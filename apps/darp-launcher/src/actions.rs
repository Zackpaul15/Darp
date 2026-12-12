//! The write actions of the Game settings and Tools pages, each guarded by
//! `procs::guard` (passed in, so the tests can refuse): a setting stepped in
//! `settings.ini`, a backup, and the cache moved aside. Every guard is asked
//! twice: before anything is shown or read for the action, and again right
//! before the write, since the game can start in between.
//!
//! Each returns the line the page shows, with its tone.

use std::ffi::OsStr;
use std::path::Path;

use crate::cache_clear::{self, ClearError, ClearPlan};
use crate::logic::{DEFAULT_KEEP_SNAPSHOTS, backup_saves};
use crate::settings_file::{SaveError, SettingsFile};
use crate::settings_table::find;
use crate::ui::Tone;
use crate::ui::content::{NO_SETTINGS_FILE, RELOADED, step_text};

/// The actions' names in the guard's message.
pub const CHANGING_SETTINGS: &str = "Changing settings";
pub const BACKING_UP: &str = "Backing up saves";
pub const CLEARING: &str = "Clearing the cache";

/// What `procs::guard` is: `Ok` when no Darp game runs, else the message.
pub trait Guard: Fn(&str) -> Result<(), String> {}
impl<F: Fn(&str) -> Result<(), String>> Guard for F {}

/// Steps setting `key` by `step` in `held` (the file as last read; `None`:
/// there is none) and saves it to `path`. `None` when it was saved; else
/// the message. The caller reads the file again either way (R12): a save
/// may have been normalised, and a refused one leaves the newer file.
pub fn step_setting(
    path: &Path,
    held: Option<&SettingsFile>,
    key: &str,
    step: i32,
    guard: impl Guard,
) -> Option<(String, Tone)> {
    if let Err(e) = guard(CHANGING_SETTINGS) {
        return Some((e, Tone::Bad));
    }
    let (Some(held), Some(setting)) = (held, find(key)) else {
        return Some((NO_SETTINGS_FILE.to_owned(), Tone::Warn));
    };
    let mut file = held.clone();
    file.set(key, &step_text(setting, &held.pick(setting), step));
    // The game may have started since: ask again right before writing.
    if let Err(e) = guard(CHANGING_SETTINGS) {
        return Some((e, Tone::Bad));
    }
    match file.save(path) {
        Ok(()) => None,
        Err(SaveError::ChangedSinceRead) => Some((RELOADED.to_owned(), Tone::Warn)),
        Err(SaveError::Io(e)) => Some((format!("Could not save settings.ini: {e}"), Tone::Bad)),
    }
}

/// Backs the saves up now (`logic::backup_saves`, the newest
/// `DEFAULT_KEEP_SNAPSHOTS` kept), unless a game runs.
pub fn run_backup(data_dir: &Path, backups_dir: &Path, guard: impl Guard) -> (String, Tone) {
    if let Err(e) = guard(BACKING_UP) {
        return (e, Tone::Bad);
    }
    let report = backup_saves(data_dir, backups_dir, DEFAULT_KEEP_SNAPSHOTS);
    let tone = match &report.result {
        Ok(Some(_)) => Tone::Good,
        Ok(None) => Tone::Muted,
        Err(_) => Tone::Bad,
    };
    (report.summary(), tone)
}

/// The Clear cache plan for the confirmation: the folder the runtime will
/// use (`pipelines_target`, from the launch's `root`, the cache folder, the
/// current `settings.ini` and `LARP_PIPELINE_CACHE_DIR`), measured by
/// `plan_clear` with the same `root` and `cache_dir` (R21). The guard is
/// asked before the folder is measured and again before the plan is
/// returned to be shown.
pub fn plan_clear(
    root: &Path,
    cache_dir: &Path,
    settings: &Path,
    env: Option<&OsStr>,
    now: &str,
    guard: impl Guard,
) -> Result<ClearPlan, (String, Tone)> {
    guard(CLEARING).map_err(|e| (e, Tone::Bad))?;
    // A file that cannot be read is as none: the runtime then uses its own.
    let file = SettingsFile::read(settings).ok();
    let target = cache_clear::pipelines_target(root, cache_dir, file.as_ref(), env);
    let plan = cache_clear::plan_clear(root, cache_dir, &target, now).map_err(|e| match e {
        ClearError::NothingToClear => (
            format!("Nothing to clear: {} holds no shaders.", target.display()),
            Tone::Muted,
        ),
        e => (format!("Could not clear the cache: {e}"), Tone::Bad),
    })?;
    guard(CLEARING).map_err(|e| (e, Tone::Bad))?;
    Ok(plan)
}

/// Moves the cache aside as `plan` says (`cache_clear::clear`), unless a
/// game runs.
pub fn run_clear(plan: &ClearPlan, guard: impl Guard) -> (String, Tone) {
    if let Err(e) = guard(CLEARING) {
        return (e, Tone::Bad);
    }
    match cache_clear::clear(plan) {
        Ok(()) => (
            format!(
                "Cache cleared: set aside as {}. The next start rebuilds shaders.",
                plan.aside.file_name().map_or_else(
                    || plan.aside.display().to_string(),
                    |n| n.to_string_lossy().into_owned()
                )
            ),
            Tone::Good,
        ),
        Err(e @ ClearError::ClearedButPreviousKept { .. }) => (e.to_string(), Tone::Warn),
        Err(ClearError::NothingToClear) => (
            "Nothing to clear: the cache is empty.".to_owned(),
            Tone::Muted,
        ),
        Err(e) => (format!("Could not clear the cache: {e}"), Tone::Bad),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::fs;
    use std::path::PathBuf;

    use crate::ui::content::{NO_SETTINGS_FILE, RELOADED};

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "darp-launcher-actions-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A guard that counts its calls and refuses from call `refuse_at` on.
    fn counting(calls: &Cell<u32>, refuse_at: u32) -> impl Fn(&str) -> Result<(), String> + '_ {
        move |action| {
            calls.set(calls.get() + 1);
            if calls.get() >= refuse_at {
                Err(format!(
                    "A Darp game is running. {action} is only possible while it is closed."
                ))
            } else {
                Ok(())
            }
        }
    }

    const FILE: &[u8] = b"[picture]\r\nframe_rate = 60 ; mine\r\nhdr = on\r\n";

    #[test]
    fn a_step_writes_then_the_file_is_read_again_and_a_newer_file_wins() {
        let dir = scratch("step");
        let path = dir.join("settings.ini");
        fs::write(&path, FILE).unwrap();
        let held = SettingsFile::read(&path).unwrap();

        // Saved: only that line changes; the file read again shows it (R12).
        let calls = Cell::new(0);
        assert_eq!(
            step_setting(&path, Some(&held), "frame_rate", 1, counting(&calls, 99)),
            None
        );
        assert_eq!(
            calls.get(),
            2,
            "asked before the change and right before the write"
        );
        assert_eq!(
            fs::read(&path).unwrap(),
            b"[picture]\r\nframe_rate = 120 ; mine\r\nhdr = on\r\n"
        );
        let again = SettingsFile::read(&path).unwrap();
        assert_eq!(again.value("frame_rate"), Some("120"));

        // A save against the older read is refused: F10's change stays.
        let f10 = b"[picture]\r\nframe_rate = 30\r\nhdr = off\r\n";
        fs::write(&path, f10).unwrap();
        assert_eq!(
            step_setting(&path, Some(&again), "hdr", 1, counting(&Cell::new(0), 99)),
            Some((RELOADED.to_owned(), Tone::Warn))
        );
        assert_eq!(fs::read(&path).unwrap(), f10);

        // No file: nothing is made.
        let missing = dir.join("none.ini");
        assert_eq!(
            step_setting(&missing, None, "hdr", 1, counting(&Cell::new(0), 99)),
            Some((NO_SETTINGS_FILE.to_owned(), Tone::Warn))
        );
        assert!(!missing.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn writes_are_guarded_before_and_right_before_writing() {
        let dir = scratch("guard");
        let path = dir.join("settings.ini");
        fs::write(&path, FILE).unwrap();
        let held = SettingsFile::read(&path).unwrap();
        // A game is running from the start, or starts between the two asks:
        // either way nothing is written.
        for refuse_at in [1, 2] {
            let calls = Cell::new(0);
            let (text, tone) = step_setting(
                &path,
                Some(&held),
                "frame_rate",
                1,
                counting(&calls, refuse_at),
            )
            .expect("refused");
            assert!(text.contains("Changing settings"), "{text}");
            assert_eq!(tone, Tone::Bad);
            assert_eq!(calls.get(), refuse_at);
            assert_eq!(fs::read(&path).unwrap(), FILE);
        }

        // Back up saves: refused, nothing is copied.
        let data = dir.join("data");
        fs::create_dir_all(data.join("7952987A").join("saves")).unwrap();
        fs::write(data.join("7952987A").join("saves").join("slot"), b"save").unwrap();
        let backups = dir.join("backups").join("saves");
        let (text, tone) = run_backup(&data, &backups, counting(&Cell::new(0), 1));
        assert!(text.contains("Backing up saves"), "{text}");
        assert_eq!(tone, Tone::Bad);
        assert!(!backups.exists());
        let (text, tone) = run_backup(&data, &backups, counting(&Cell::new(0), 99));
        assert!(text.starts_with("Saves backed up to"), "{text}");
        assert_eq!(tone, Tone::Good);
        assert_eq!(crate::logic::completed_snapshots(&backups).len(), 1);

        // Clear cache: asked before measuring and before showing the plan;
        // the clear asks once more and, refused, moves nothing.
        let root = dir.join("root");
        let cache = root.join("cache");
        let pipelines = cache.join("pipelines");
        fs::create_dir_all(&pipelines).unwrap();
        fs::write(pipelines.join("blob"), vec![7u8; 2048]).unwrap();
        let settings = root.join("data").join("7952987A").join("settings.ini");
        for refuse_at in [1, 2] {
            let calls = Cell::new(0);
            let refused = plan_clear(
                &root,
                &cache,
                &settings,
                None,
                "20261212-1430",
                counting(&calls, refuse_at),
            );
            assert!(
                matches!(&refused, Err((t, Tone::Bad)) if t.contains("Clearing the cache")),
                "{refused:?}"
            );
            assert_eq!(calls.get(), refuse_at);
        }
        let calls = Cell::new(0);
        let plan = plan_clear(
            &root,
            &cache,
            &settings,
            None,
            "20261212-1430",
            counting(&calls, 99),
        )
        .expect("a plan");
        assert_eq!(calls.get(), 2);
        assert_eq!(plan.size_bytes, 2048);
        let (text, tone) = run_clear(&plan, counting(&Cell::new(0), 1));
        assert!(text.contains("Clearing the cache"), "{text}");
        assert_eq!(tone, Tone::Bad);
        assert!(pipelines.join("blob").is_file(), "nothing moved");
        assert!(!plan.aside.exists());
        let (text, tone) = run_clear(&plan, counting(&Cell::new(0), 99));
        assert_eq!(tone, Tone::Good, "{text}");
        assert!(plan.aside.join("blob").is_file());
        assert!(pipelines.is_dir() && fs::read_dir(&pipelines).unwrap().next().is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_plan_uses_the_launch_root_for_its_target() {
        // R21: a relative pipeline_cache_dir is under the folder the game is
        // started in (`root`), and plan_clear gets that same root.
        let dir = scratch("r21");
        let root = dir.join("root");
        let cache = root.join("cache");
        fs::create_dir_all(&cache).unwrap();
        let pso = root.join("pso");
        fs::create_dir_all(&pso).unwrap();
        fs::write(pso.join("blob"), b"x").unwrap();
        let settings = root.join("data").join("7952987A").join("settings.ini");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(&settings, b"[layer]\r\npipeline_cache_dir = pso\r\n").unwrap();
        let plan = plan_clear(
            &root,
            &cache,
            &settings,
            None,
            "20261212-1430",
            |_: &str| Ok(()),
        )
        .expect("a plan");
        assert_eq!(plan.target, std::path::absolute(&pso).unwrap());
        assert_eq!(plan.root, std::path::absolute(&root).unwrap());
        assert_eq!(plan.cache_dir, std::path::absolute(&cache).unwrap());
        assert_eq!(
            plan.aside,
            std::path::absolute(root.join("pso-cleared-20261212-1430")).unwrap()
        );

        // LARP_PIPELINE_CACHE_DIR wins over the file, as in the runtime.
        let other = root.join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("blob"), b"x").unwrap();
        let plan = plan_clear(
            &root,
            &cache,
            &settings,
            Some(OsStr::new("other")),
            "20261212-1430",
            |_: &str| Ok(()),
        )
        .expect("a plan");
        assert_eq!(plan.target, std::path::absolute(&other).unwrap());

        // Nothing there: said plainly, not as an error.
        fs::remove_file(other.join("blob")).unwrap();
        let empty = plan_clear(
            &root,
            &cache,
            &settings,
            Some(OsStr::new("other")),
            "20261212-1430",
            |_: &str| Ok(()),
        );
        let Err((text, tone)) = empty else {
            panic!("{empty:?}")
        };
        assert!(text.starts_with("Nothing to clear"), "{text}");
        assert_eq!(tone, Tone::Muted);
        let _ = fs::remove_dir_all(&dir);
    }
}
