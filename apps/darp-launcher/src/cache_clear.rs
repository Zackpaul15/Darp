//! Clear cache: the pipelines folder is moved aside, never deleted.
//!
//! The folder the runtime keeps compiled pipelines in is renamed on the same drive to
//! `<target>-cleared-<yyyymmdd-hhmm>`, so it can be had back by renaming it back. One such
//! copy is kept: the next clear deletes the one before. An empty folder takes the old one's
//! place, with a copy of its seed link (`fallback-parent.txt`), so a read-only sibling cache
//! named there keeps seeding it. Only the pipelines folder is touched: `shaders`, `images`
//! and `dstorage` beside it stay, and the seed cache is never touched or measured.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::settings_file::SettingsFile;

/// What clearing would do, for the confirmation; [`clear`] does it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClearPlan {
    /// The folder the runtime keeps compiled pipelines in.
    pub target: PathBuf,
    /// Where `target` is moved to: `<target>-cleared-<yyyymmdd-hhmm>` beside it.
    pub aside: PathBuf,
    /// The copy an earlier clear set aside, deleted once `target` has moved.
    pub previous: Option<PathBuf>,
    /// Bytes of the files under `target`, links not followed.
    pub size_bytes: u64,
    /// `target` is a `pipelines` folder with a seed link, copied into the new empty folder.
    pub keeps_seed_link: bool,
}

#[derive(Debug)]
pub enum ClearError {
    /// The folder is not there, or holds nothing but its seed link.
    NothingToClear,
    /// This path is a junction, a symbolic link or another reparse point.
    IsLink(PathBuf),
    Io(io::Error),
}

impl fmt::Display for ClearError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClearError::NothingToClear => f.write_str("There is nothing to clear."),
            ClearError::IsLink(path) => write!(
                f,
                "{} is a link to another folder (a junction or symbolic link). \
                 Darp does not clear the cache through a link.",
                path.display()
            ),
            ClearError::Io(e) => write!(f, "{e}"),
        }
    }
}

/// The marker naming read-only sibling caches that seed this one (`larp-gpu`
/// `pipeline/blobs.rs` `FALLBACK_PARENT_FILE`).
const SEED_LINK: &str = "fallback-parent.txt";

/// The marker file at the root of a source tree (`larp_core::policy::ROOT_MARKER`).
const ROOT_MARKER: &str = ".larp-root";

/// `FILE_ATTRIBUTE_REPARSE_POINT`: junctions, symbolic links and other reparse points.
const REPARSE_POINT: u32 = 0x400;

/// The pipelines folder the runtime uses, as `apps/larp/src/run.rs` `pipelines_dir` finds
/// it: `LARP_PIPELINE_CACHE_DIR` (`env`), else `pipeline_cache_dir` in `settings` (its last
/// line), else `<cache_dir>\pipelines`.
///
/// - Both values are read as `larp_core::config::pipelines_override` reads them: surrounding
///   spaces and quotes go; empty is as unset; `default` (any case) in the file is as unset.
/// - A file value with a byte that is not text (U+FFFD) is as not written, as the runtime's
///   `layer_value` takes it (ruling R13).
/// - A full path is made full as the runtime's `cache_dir_at` makes it (`std::path::absolute`:
///   `.` and `..` resolved). Where the runtime would say it cannot be used and take the
///   cache's own, so does this: inside a source tree (an ancestor holds `.larp-root`), or a
///   file is where the folder should be. A folder that is not there and that the runtime
///   could not make is not foreseen: it would have to be made to know.
/// - A relative value is given back as it is. The runtime makes it full against its own
///   working folder, which this function does not know; [`plan_clear`] refuses it.
pub fn pipelines_target(
    cache_dir: &Path,
    settings: Option<&SettingsFile>,
    env: Option<&OsStr>,
) -> PathBuf {
    let own = || cache_dir.join("pipelines");
    let setting = settings
        .and_then(|s| s.value("pipeline_cache_dir"))
        .filter(|v| !v.contains('\u{FFFD}'));
    let Some(dir) = pipelines_override(env, setting) else {
        return own();
    };
    if !dir.is_absolute() {
        return dir;
    }
    match std::path::absolute(&dir) {
        Ok(dir) if !inside_source_tree(&dir) && !fs::metadata(&dir).is_ok_and(|m| !m.is_dir()) => {
            dir
        }
        _ => own(),
    }
}

/// `larp_core::config::pipelines_override`, the folder only.
fn pipelines_override(env: Option<&OsStr>, setting: Option<&str>) -> Option<PathBuf> {
    let env = env.map(|v| v.to_str().map_or(v, |s| OsStr::new(unquoted(s))));
    if let Some(dir) = env.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let dir = setting
        .map(unquoted)
        .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("default"))?;
    Some(PathBuf::from(dir))
}

fn unquoted(value: &str) -> &str {
    value.trim().trim_matches('"').trim()
}

/// `larp_core::policy::ensure_outside_repo` refuses `dir`: an ancestor (or `dir`) holds the
/// source tree's marker file. Read only; the path is not resolved through links.
fn inside_source_tree(dir: &Path) -> bool {
    dir.ancestors().any(|a| a.join(ROOT_MARKER).is_file())
}

/// What clearing `target` at `now` (`yyyymmdd-hhmm`) would do. Reads only.
///
/// - [`ClearError::NothingToClear`]: `target` is not there, or holds nothing but its seed
///   link (just cleared), so a second click cannot delete the copy set aside a moment ago.
/// - [`ClearError::IsLink`]: `target`, or the folder it sits in, is a reparse point.
/// - [`ClearError::Io`]: `target` is not a full path or not a folder, `now` is not a plain
///   name, or a read failed.
///
/// `aside` is `<target>-cleared-<now>` beside `target`; when a copy of that minute is there
/// already, `-2`, `-3`, ... is added. `previous` is the oldest by name of the folders beside
/// `target` named `<target name>-cleared-*` (any case) that are no link. `size_bytes` counts
/// the files under `target`, never entering a reparse point.
pub fn plan_clear(target: &Path, now: &str) -> Result<ClearPlan, ClearError> {
    if !target.is_absolute() {
        return Err(invalid(format!(
            "{} is not a full path, so the folder the game uses is not known",
            target.display()
        )));
    }
    if now.is_empty() || now.contains(['\\', '/', ':']) {
        return Err(invalid(format!(
            "{now:?} is not a time for a folder's name"
        )));
    }
    let target = std::path::absolute(target).map_err(ClearError::Io)?;
    let (parent, name) = parent_and_name(&target)?;
    let meta = match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(ClearError::NothingToClear),
        meta => meta.map_err(ClearError::Io)?,
    };
    refuse_link(parent)?;
    if is_reparse(&meta) {
        return Err(ClearError::IsLink(target));
    }
    if !meta.is_dir() {
        return Err(invalid(format!("{} is not a folder", target.display())));
    }
    let only_seed_link = fs::read_dir(&target)
        .map_err(ClearError::Io)?
        .map(|e| e.map(|e| e.file_name()))
        .collect::<io::Result<Vec<_>>>()
        .map_err(ClearError::Io)?
        .iter()
        .all(|n| n.eq_ignore_ascii_case(SEED_LINK));
    if only_seed_link {
        return Err(ClearError::NothingToClear);
    }
    let size_bytes = size_of(&target).map_err(ClearError::Io)?;
    let keeps_seed_link =
        name.eq_ignore_ascii_case("pipelines") && regular_file(&target.join(SEED_LINK));

    let prefix = format!("{}-cleared-", name.to_string_lossy()).to_lowercase();
    let mut copies = Vec::new();
    for entry in fs::read_dir(parent).map_err(ClearError::Io)? {
        let entry = entry.map_err(ClearError::Io)?;
        let file_name = entry.file_name();
        if !file_name
            .to_string_lossy()
            .to_lowercase()
            .starts_with(&prefix)
        {
            continue;
        }
        // On Windows a directory entry's metadata is the entry's own: a link is not followed.
        let meta = entry.metadata().map_err(ClearError::Io)?;
        if meta.is_dir() && !is_reparse(&meta) {
            copies.push(file_name);
        }
    }
    copies.sort_by_key(|n| n.to_string_lossy().to_lowercase());
    let previous = copies.first().map(|n| parent.join(n));

    let mut aside = None;
    for n in 1..100 {
        let mut aside_name = name.to_os_string();
        aside_name.push("-cleared-");
        aside_name.push(now);
        if n > 1 {
            aside_name.push(format!("-{n}"));
        }
        let path = parent.join(&aside_name);
        if !exists(&path).map_err(ClearError::Io)? {
            aside = Some(path);
            break;
        }
    }
    let aside = aside.ok_or_else(|| {
        ClearError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "too many copies set aside at {now} beside {}",
                target.display()
            ),
        ))
    })?;

    Ok(ClearPlan {
        target,
        aside,
        previous,
        size_bytes,
        keeps_seed_link,
    })
}

/// Clears as `plan` says. Callers must call `procs::guard` right before this: it does not
/// look for a running game itself.
///
/// The steps, in this order, so a failed step never leaves the cache missing:
/// 1. The plan is checked again: `target` is a folder and no link, nor is the folder it sits
///    in; `aside` is free; the seed link (if kept) is still a plain file.
/// 2. `target` is renamed to `aside` (same folder, so same drive). If this fails, nothing
///    has been deleted.
/// 3. An empty `target` is made and the seed link copied into it. If this fails, what was
///    made is taken away and `aside` is renamed back.
/// 4. Only then `previous` is deleted with `std::fs::remove_dir_all`, which takes a junction
///    or link inside it away without following it. A failure here is reported, but the
///    clear itself has happened.
pub fn clear(plan: &ClearPlan) -> Result<(), ClearError> {
    let (parent, name) = parent_and_name(&plan.target)?;
    // Only a `<target name>-cleared-*` folder beside the target can be made or deleted.
    let prefix = format!("{}-cleared-", name.to_string_lossy()).to_lowercase();
    let beside = |p: &Path| {
        p.parent() == Some(parent)
            && p.file_name()
                .is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with(&prefix))
    };
    if !beside(&plan.aside)
        || plan
            .previous
            .as_deref()
            .is_some_and(|p| !beside(p) || p == plan.aside)
    {
        return Err(invalid(
            "the plan's folders are not beside the one to clear".to_owned(),
        ));
    }
    // 1.
    let meta = match fs::symlink_metadata(&plan.target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(ClearError::NothingToClear),
        meta => meta.map_err(ClearError::Io)?,
    };
    refuse_link(parent)?;
    if is_reparse(&meta) {
        return Err(ClearError::IsLink(plan.target.clone()));
    }
    if !meta.is_dir() {
        return Err(invalid(format!(
            "{} is not a folder",
            plan.target.display()
        )));
    }
    if exists(&plan.aside).map_err(ClearError::Io)? {
        return Err(ClearError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} is there already", plan.aside.display()),
        )));
    }
    if plan.keeps_seed_link && !regular_file(&plan.target.join(SEED_LINK)) {
        return Err(invalid(format!(
            "the seed link in {} changed since the plan",
            plan.target.display()
        )));
    }
    // 2.
    fs::rename(&plan.target, &plan.aside).map_err(ClearError::Io)?;
    // 3.
    if let Err(e) = fs::create_dir(&plan.target) {
        return Err(put_back(plan, e, false));
    }
    if plan.keeps_seed_link
        && let Err(e) = fs::copy(plan.aside.join(SEED_LINK), plan.target.join(SEED_LINK))
    {
        return Err(put_back(plan, e, true));
    }
    // 4.
    if let Some(previous) = &plan.previous {
        delete_previous(previous).map_err(|e| {
            ClearError::Io(io::Error::new(
                e.kind(),
                format!(
                    "the cache was cleared (moved to {}), but the copy set aside before, {}, \
                     was not deleted: {e}",
                    plan.aside.display(),
                    previous.display()
                ),
            ))
        })?;
    }
    Ok(())
}

/// Step 3 failed: what step 3 made goes (`made`: the new folder was made), and the cache
/// is renamed back. Neither removal can delete more than step 3 made.
fn put_back(plan: &ClearPlan, e: io::Error, made: bool) -> ClearError {
    if made {
        let _ = fs::remove_file(plan.target.join(SEED_LINK));
        let _ = fs::remove_dir(&plan.target);
    }
    let what = match fs::rename(&plan.aside, &plan.target) {
        Ok(()) => "nothing was changed".to_owned(),
        Err(back) => format!(
            "the cache is at {} (moving it back failed: {back})",
            plan.aside.display()
        ),
    };
    ClearError::Io(io::Error::new(
        e.kind(),
        format!(
            "could not make a new {}: {e}; {what}",
            plan.target.display()
        ),
    ))
}

fn delete_previous(previous: &Path) -> io::Result<()> {
    match fs::symlink_metadata(previous) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(meta) if is_reparse(&meta) || !meta.is_dir() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "it is no longer a plain folder",
        )),
        Ok(_) => fs::remove_dir_all(previous),
    }
}

fn parent_and_name(target: &Path) -> Result<(&Path, &OsStr), ClearError> {
    match (target.parent(), target.file_name()) {
        (Some(parent), Some(name)) => Ok((parent, name)),
        _ => Err(invalid(format!(
            "{} is not a folder that can be cleared",
            target.display()
        ))),
    }
}

/// [`ClearError::IsLink`] when `dir` is a reparse point.
fn refuse_link(dir: &Path) -> Result<(), ClearError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if is_reparse(&meta) => Err(ClearError::IsLink(dir.to_path_buf())),
        Ok(_) => Ok(()),
        Err(e) => Err(ClearError::Io(e)),
    }
}

fn is_reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & REPARSE_POINT != 0
}

/// A file that is no link.
fn regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !is_reparse(&m))
}

/// Anything at `path`, a link included (not followed).
fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Bytes of the files under `dir`, never entering a reparse point (nor counting one).
fn size_of(dir: &Path) -> io::Result<u64> {
    let mut total = 0;
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            // The entry's own metadata: a link is not followed.
            let meta = entry.metadata()?;
            if is_reparse(&meta) {
                continue;
            }
            if meta.is_dir() {
                dirs.push(entry.path());
            } else {
                total += meta.len();
            }
        }
    }
    Ok(total)
}

fn invalid(message: String) -> ClearError {
    ClearError::Io(io::Error::new(io::ErrorKind::InvalidInput, message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::process::Command;

    const SEED: &[u8] = b"v1.2.4-amd-base-6778ad2\n";

    fn scratch(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("darp-launcher-cache-{tag}-{}", std::process::id()));
        if dir.exists() {
            fs::remove_dir_all(&dir).unwrap();
        }
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn settings(dir: &Path, bytes: &[u8]) -> SettingsFile {
        let path = dir.join("settings.ini");
        fs::write(&path, bytes).unwrap();
        SettingsFile::read(&path).unwrap()
    }

    /// `link` made a junction to `to` with `mklink /J`; false (and said) when that fails.
    fn junction(link: &Path, to: &Path) -> bool {
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(to)
            .output()
            .is_ok_and(|o| o.status.success());
        if !made {
            println!(
                "skipped: could not make a junction {} -> {}",
                link.display(),
                to.display()
            );
        }
        made
    }

    /// A workspace-like cache: `caches/v1/{pipelines,shaders,images,dstorage}` and a seed
    /// cache `caches/base/pipelines` beside it.
    fn cache(root: &Path, seed_link: bool) -> PathBuf {
        let cache = root.join("caches").join("v1");
        write(
            &cache.join("pipelines").join("blobs-x").join("a.bin"),
            &[1; 100],
        );
        write(&cache.join("pipelines").join("b.bin"), &[2; 23]);
        if seed_link {
            write(&cache.join("pipelines").join("fallback-parent.txt"), SEED);
        }
        write(&cache.join("shaders").join("s.bin"), b"s");
        write(&cache.join("images").join("i.bin"), b"i");
        write(&cache.join("dstorage").join("data.bin"), b"d");
        let base = root.join("caches").join("base").join("pipelines");
        write(&base.join("blobs-x").join("seed.bin"), b"seed");
        cache
    }

    fn assert_neighbours_stay(root: &Path) {
        let cache = root.join("caches").join("v1");
        assert_eq!(fs::read(cache.join("shaders").join("s.bin")).unwrap(), b"s");
        assert_eq!(fs::read(cache.join("images").join("i.bin")).unwrap(), b"i");
        assert_eq!(
            fs::read(cache.join("dstorage").join("data.bin")).unwrap(),
            b"d"
        );
        let seed = root.join("caches").join("base").join("pipelines");
        assert_eq!(
            fs::read(seed.join("blobs-x").join("seed.bin")).unwrap(),
            b"seed"
        );
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn target_prefers_env_then_setting_then_cache() {
        let dir = scratch("target");
        let cache = dir.join("cache");
        let env_dir = dir.join("env pso");
        let set_dir = dir.join("set").join("pipelines");
        let with_setting = settings(
            &dir,
            format!(
                "[layer]\npipeline_cache_dir = D:\\earlier\npipeline_cache_dir = \"{}\" ; mine\n",
                set_dir.display()
            )
            .as_bytes(),
        );
        let env = env_dir.as_os_str();

        // The environment first, trimmed and unquoted as the runtime reads it.
        assert_eq!(
            pipelines_target(&cache, Some(&with_setting), Some(env)),
            env_dir
        );
        let quoted = OsString::from(format!(" \"{}\" ", env_dir.display()));
        assert_eq!(
            pipelines_target(&cache, Some(&with_setting), Some(&quoted)),
            env_dir
        );
        assert_eq!(pipelines_target(&cache, None, Some(env)), env_dir);
        // Then the file's last `pipeline_cache_dir` line; an empty variable is as unset.
        assert_eq!(pipelines_target(&cache, Some(&with_setting), None), set_dir);
        assert_eq!(
            pipelines_target(&cache, Some(&with_setting), Some(OsStr::new(""))),
            set_dir
        );
        assert_eq!(
            pipelines_target(&cache, Some(&with_setting), Some(OsStr::new("\"\""))),
            set_dir
        );
        // Then the cache's own.
        assert_eq!(
            pipelines_target(&cache, None, None),
            cache.join("pipelines")
        );
        for nothing in ["default", "Default", " DEFAULT ", "", "\"\""] {
            let file = settings(
                &dir,
                format!("[layer]\npipeline_cache_dir = {nothing}\n").as_bytes(),
            );
            assert_eq!(
                pipelines_target(&cache, Some(&file), None),
                cache.join("pipelines"),
                "{nothing:?}"
            );
            assert_eq!(
                pipelines_target(&cache, Some(&file), Some(env)),
                env_dir,
                "{nothing:?}"
            );
        }
        let unrelated = settings(&dir, b"[picture]\nresolution = 1440p\n");
        assert_eq!(
            pipelines_target(&cache, Some(&unrelated), None),
            cache.join("pipelines")
        );
        // A full path is taken as the runtime's `std::path::absolute` gives it.
        let dotted = settings(
            &dir,
            format!(
                "[layer]\npipeline_cache_dir = {}\\x\\..\\y\n",
                dir.display()
            )
            .as_bytes(),
        );
        assert_eq!(pipelines_target(&cache, Some(&dotted), None), dir.join("y"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Ruling R13: a value with a code-page byte (read as U+FFFD) is as not written, as the
    /// runtime's `layer_value` takes it.
    #[test]
    fn a_setting_with_a_replaced_byte_is_as_not_written() {
        let dir = scratch("fffd");
        let cache = dir.join("cache");
        let file = settings(
            &dir,
            b"[layer]\npipeline_cache_dir = C:\\caf\xE9\\pipelines\n",
        );
        assert!(
            file.value("pipeline_cache_dir")
                .unwrap()
                .contains('\u{FFFD}')
        );
        assert_eq!(
            pipelines_target(&cache, Some(&file), None),
            cache.join("pipelines")
        );
        let env = dir.join("env");
        assert_eq!(
            pipelines_target(&cache, Some(&file), Some(env.as_os_str())),
            env
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Where the runtime would say the folder cannot be used and take the cache's own, so
    /// does the launcher: inside a source tree, or a file where the folder should be.
    #[test]
    fn target_falls_back_where_the_runtime_would() {
        let dir = scratch("fallback");
        let cache = dir.join("cache");
        write(&dir.join("repo").join(".larp-root"), b"");
        let in_repo = dir.join("repo").join("out").join("pipelines");
        assert_eq!(
            pipelines_target(&cache, None, Some(in_repo.as_os_str())),
            cache.join("pipelines")
        );
        let a_file = dir.join("not-a-folder");
        write(&a_file, b"x");
        assert_eq!(
            pipelines_target(&cache, None, Some(a_file.as_os_str())),
            cache.join("pipelines")
        );
        // A folder that is not there yet is still the one asked for.
        let missing = dir.join("later").join("pipelines");
        assert_eq!(
            pipelines_target(&cache, None, Some(missing.as_os_str())),
            missing
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The runtime makes a relative value full against its own working folder, which this
    /// function does not know: the value is given back as it is, and `plan_clear` refuses it.
    #[test]
    fn a_relative_target_is_kept_and_refused() {
        let dir = scratch("relative");
        let cache = dir.join("cache");
        for value in [r"pso\here", r"\pso", r"C:pso"] {
            let file = settings(
                &dir,
                format!("[layer]\npipeline_cache_dir = {value}\n").as_bytes(),
            );
            let target = pipelines_target(&cache, Some(&file), None);
            assert_eq!(target, PathBuf::from(value));
            assert!(matches!(
                plan_clear(&target, "20261212-1030"),
                Err(ClearError::Io(e)) if e.kind() == io::ErrorKind::InvalidInput
            ));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_reports_size_and_previous_copy() {
        let root = scratch("plan");
        let cache = cache(&root, false);
        let target = cache.join("pipelines");
        // Not set aside copies: another name, a file, a different prefix.
        fs::create_dir(cache.join("pipelines-old")).unwrap();
        write(&cache.join("pipelines-cleared-note.txt"), b"n");
        fs::create_dir(cache.join("shaders-cleared-20261101-0900")).unwrap();

        let plan = plan_clear(&target, "20261212-1030").unwrap();
        assert_eq!(
            plan,
            ClearPlan {
                target: target.clone(),
                aside: cache.join("pipelines-cleared-20261212-1030"),
                previous: None,
                size_bytes: 123,
                keeps_seed_link: false,
            }
        );

        // With set aside copies, the oldest is the one named.
        fs::create_dir(cache.join("pipelines-cleared-20261111-0900")).unwrap();
        fs::create_dir(cache.join("Pipelines-Cleared-20261101-0900")).unwrap();
        let plan = plan_clear(&target, "20261212-1030").unwrap();
        assert_eq!(
            plan.previous,
            Some(cache.join("Pipelines-Cleared-20261101-0900"))
        );
        assert_eq!(plan.size_bytes, 123);

        // A seed link is counted and kept.
        write(&target.join("fallback-parent.txt"), SEED);
        let plan = plan_clear(&target, "20261212-1030").unwrap();
        assert!(plan.keeps_seed_link);
        assert_eq!(plan.size_bytes, 123 + SEED.len() as u64);
        let _ = fs::remove_dir_all(&root);
    }

    /// A seed link is kept only in a folder named `pipelines`: the runtime reads it nowhere else.
    #[test]
    fn a_seed_link_outside_a_pipelines_folder_is_not_kept() {
        let root = scratch("noseed");
        let target = root.join("pso");
        write(&target.join("a.bin"), b"a");
        write(&target.join("fallback-parent.txt"), SEED);
        let plan = plan_clear(&target, "20261212-1030").unwrap();
        assert!(!plan.keeps_seed_link);
        assert_eq!(plan.aside, root.join("pso-cleared-20261212-1030"));
        clear(&plan).unwrap();
        assert!(names(&target).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    /// Two clears in one minute: the second copy's name gets a number, so the first is
    /// never renamed over.
    #[test]
    fn a_taken_minute_gets_a_number() {
        let root = scratch("minute");
        let cache = cache(&root, false);
        let target = cache.join("pipelines");
        fs::create_dir(cache.join("pipelines-cleared-20261212-1030")).unwrap();
        let plan = plan_clear(&target, "20261212-1030").unwrap();
        assert_eq!(plan.aside, cache.join("pipelines-cleared-20261212-1030-2"));
        assert_eq!(
            plan.previous,
            Some(cache.join("pipelines-cleared-20261212-1030"))
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clear_moves_aside_and_keeps_seed_link() {
        let root = scratch("clear");
        let cache = cache(&root, true);
        let target = cache.join("pipelines");
        let plan = plan_clear(&target, "20261212-1030").unwrap();
        assert!(plan.keeps_seed_link);
        clear(&plan).unwrap();

        assert_eq!(names(&target), ["fallback-parent.txt"]);
        assert_eq!(fs::read(target.join("fallback-parent.txt")).unwrap(), SEED);
        let aside = cache.join("pipelines-cleared-20261212-1030");
        assert_eq!(
            fs::read(aside.join("blobs-x").join("a.bin")).unwrap(),
            [1; 100]
        );
        assert_eq!(fs::read(aside.join("b.bin")).unwrap(), [2; 23]);
        assert_eq!(fs::read(aside.join("fallback-parent.txt")).unwrap(), SEED);
        assert_eq!(
            names(&cache),
            [
                "dstorage",
                "images",
                "pipelines",
                "pipelines-cleared-20261212-1030",
                "shaders"
            ]
        );
        assert_neighbours_stay(&root);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn second_clear_deletes_the_first_aside_only() {
        let root = scratch("second");
        let cache = cache(&root, true);
        let target = cache.join("pipelines");
        fs::create_dir(cache.join("pipelines-old")).unwrap();
        clear(&plan_clear(&target, "20261212-1030").unwrap()).unwrap();
        write(&target.join("blobs-x").join("new.bin"), b"new");

        let plan = plan_clear(&target, "20261212-1130").unwrap();
        let first = cache.join("pipelines-cleared-20261212-1030");
        assert_eq!(plan.previous, Some(first.clone()));
        clear(&plan).unwrap();

        assert!(!first.exists());
        let second = cache.join("pipelines-cleared-20261212-1130");
        assert_eq!(
            fs::read(second.join("blobs-x").join("new.bin")).unwrap(),
            b"new"
        );
        assert_eq!(names(&target), ["fallback-parent.txt"]);
        assert_eq!(
            names(&cache),
            [
                "dstorage",
                "images",
                "pipelines",
                "pipelines-cleared-20261212-1130",
                "pipelines-old",
                "shaders"
            ]
        );
        assert_neighbours_stay(&root);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_target_is_nothing_to_clear() {
        let root = scratch("missing");
        let cache = root.join("cache");
        fs::create_dir(&cache).unwrap();
        let target = cache.join("pipelines");
        assert!(matches!(
            plan_clear(&target, "20261212-1030"),
            Err(ClearError::NothingToClear)
        ));
        assert!(matches!(
            plan_clear(&root.join("no-cache").join("pipelines"), "20261212-1030"),
            Err(ClearError::NothingToClear)
        ));
        // Empty, or holding only its seed link (just cleared): nothing to clear either, so a
        // second click cannot delete the copy set aside a moment ago.
        fs::create_dir(&target).unwrap();
        assert!(matches!(
            plan_clear(&target, "20261212-1030"),
            Err(ClearError::NothingToClear)
        ));
        write(&target.join("fallback-parent.txt"), SEED);
        assert!(matches!(
            plan_clear(&target, "20261212-1030"),
            Err(ClearError::NothingToClear)
        ));

        // Gone between the plan and the clear: refused, and the previous copy stays.
        write(&target.join("a.bin"), b"a");
        let previous = cache.join("pipelines-cleared-20261101-0900");
        fs::create_dir(&previous).unwrap();
        let plan = plan_clear(&target, "20261212-1030").unwrap();
        assert_eq!(plan.previous.as_deref(), Some(previous.as_path()));
        fs::remove_dir_all(&target).unwrap();
        assert!(matches!(clear(&plan), Err(ClearError::NothingToClear)));
        assert!(previous.is_dir());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn junction_target_is_refused() {
        let root = scratch("junction");
        let cache = root.join("cache");
        fs::create_dir(&cache).unwrap();
        let real = root.join("real");
        write(&real.join("a.bin"), b"a");
        let target = cache.join("pipelines");
        if !junction(&target, &real) {
            return;
        }
        assert!(matches!(
            plan_clear(&target, "20261212-1030"),
            Err(ClearError::IsLink(p)) if p == target
        ));
        // A plan made by hand is refused by `clear` too, and nothing moves.
        let plan = ClearPlan {
            target: target.clone(),
            aside: cache.join("pipelines-cleared-20261212-1030"),
            previous: None,
            size_bytes: 1,
            keeps_seed_link: false,
        };
        assert!(matches!(clear(&plan), Err(ClearError::IsLink(p)) if p == target));
        assert_eq!(names(&cache), ["pipelines"]);
        assert_eq!(fs::read(real.join("a.bin")).unwrap(), b"a");
        fs::remove_dir(&target).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    /// The folder the target and its set aside copy sit in is a junction: refused.
    #[test]
    fn junction_parent_is_refused() {
        let root = scratch("junction-parent");
        let real = root.join("real-cache");
        write(&real.join("pipelines").join("a.bin"), b"a");
        let cache = root.join("cache");
        if !junction(&cache, &real) {
            return;
        }
        assert!(matches!(
            plan_clear(&cache.join("pipelines"), "20261212-1030"),
            Err(ClearError::IsLink(p)) if p == cache
        ));
        assert_eq!(names(&real), ["pipelines"]);
        fs::remove_dir(&cache).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn size_does_not_follow_a_junction_inside() {
        let root = scratch("size");
        let target = root.join("cache").join("pipelines");
        write(&target.join("a.bin"), &[0; 10]);
        let outside = root.join("outside");
        write(&outside.join("big.bin"), &[0; 1000]);
        if !junction(&target.join("j"), &outside) {
            return;
        }
        assert_eq!(plan_clear(&target, "20261212-1030").unwrap().size_bytes, 10);
        fs::remove_dir(target.join("j")).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    /// Deleting the previous copy (`std::fs::remove_dir_all`) takes away a junction inside
    /// it, never what the junction points at.
    #[test]
    fn deleting_the_previous_copy_does_not_follow_a_junction_inside() {
        let root = scratch("previous-junction");
        let cache = cache(&root, false);
        let previous = cache.join("pipelines-cleared-20261101-0900");
        write(&previous.join("old.bin"), b"old");
        let outside = root.join("outside");
        write(&outside.join("keep.bin"), b"keep");
        if !junction(&previous.join("j"), &outside) {
            return;
        }
        let plan = plan_clear(&cache.join("pipelines"), "20261212-1030").unwrap();
        assert_eq!(plan.previous.as_deref(), Some(previous.as_path()));
        clear(&plan).unwrap();
        assert!(!previous.exists());
        assert_eq!(fs::read(outside.join("keep.bin")).unwrap(), b"keep");
        let _ = fs::remove_dir_all(&root);
    }

    /// A junction named like a set aside copy is not one: never named, never deleted.
    #[test]
    fn a_linked_sibling_is_not_a_previous_copy() {
        let root = scratch("linked-sibling");
        let cache = cache(&root, false);
        let outside = root.join("outside");
        write(&outside.join("keep.bin"), b"keep");
        let link = cache.join("pipelines-cleared-20261101-0900");
        if !junction(&link, &outside) {
            return;
        }
        let plan = plan_clear(&cache.join("pipelines"), "20261212-1030").unwrap();
        assert_eq!(plan.previous, None);
        clear(&plan).unwrap();
        assert_eq!(fs::read(link.join("keep.bin")).unwrap(), b"keep");
        fs::remove_dir(&link).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    /// The rename fails (a file inside is held open with no sharing): the cache and the
    /// previous copy are both still there.
    #[test]
    fn a_failed_rename_deletes_nothing() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = scratch("rename");
        let cache = cache(&root, true);
        let target = cache.join("pipelines");
        let previous = cache.join("pipelines-cleared-20261101-0900");
        write(&previous.join("old.bin"), b"old");
        let plan = plan_clear(&target, "20261212-1030").unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(target.join("b.bin"))
            .unwrap();
        // Raw OS error 5 from the rename itself, not one of the checks before it.
        assert!(matches!(clear(&plan), Err(ClearError::Io(e)) if e.raw_os_error() == Some(5)));
        drop(held);
        assert_eq!(fs::read(target.join("b.bin")).unwrap(), [2; 23]);
        assert_eq!(fs::read(target.join("fallback-parent.txt")).unwrap(), SEED);
        assert_eq!(fs::read(previous.join("old.bin")).unwrap(), b"old");
        assert!(!plan.aside.exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// A plan made by hand that names a neighbour as the previous copy, or as where to move
    /// the cache, is refused before anything moves or goes.
    #[test]
    fn a_plan_cannot_name_a_neighbour() {
        let root = scratch("neighbour");
        let cache = cache(&root, false);
        let target = cache.join("pipelines");
        let mut plan = plan_clear(&target, "20261212-1030").unwrap();
        plan.previous = Some(cache.join("shaders"));
        assert!(
            matches!(clear(&plan), Err(ClearError::Io(e)) if e.kind() == io::ErrorKind::InvalidInput)
        );
        let mut plan = plan_clear(&target, "20261212-1030").unwrap();
        plan.aside = cache.join("elsewhere");
        assert!(
            matches!(clear(&plan), Err(ClearError::Io(e)) if e.kind() == io::ErrorKind::InvalidInput)
        );
        assert_eq!(fs::read(target.join("b.bin")).unwrap(), [2; 23]);
        assert_eq!(
            names(&cache),
            ["dstorage", "images", "pipelines", "shaders"]
        );
        assert_neighbours_stay(&root);
        let _ = fs::remove_dir_all(&root);
    }

    /// The set aside name was taken after the plan: refused before anything moves.
    #[test]
    fn a_taken_aside_name_is_refused() {
        let root = scratch("taken");
        let cache = cache(&root, false);
        let target = cache.join("pipelines");
        let plan = plan_clear(&target, "20261212-1030").unwrap();
        write(&plan.aside.join("other.bin"), b"other");
        assert!(
            matches!(clear(&plan), Err(ClearError::Io(e)) if e.kind() == io::ErrorKind::AlreadyExists)
        );
        assert_eq!(fs::read(target.join("b.bin")).unwrap(), [2; 23]);
        assert_eq!(names(&plan.aside), ["other.bin"]);
        let _ = fs::remove_dir_all(&root);
    }
}
