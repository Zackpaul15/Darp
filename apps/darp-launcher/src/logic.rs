//! Pure, unit-tested launcher logic for `Darp.exe`:
//! VRAM preset selection, FSR/DLSS DLL detection, game-dir validation,
//! log/minidump retention, rotating save snapshots,
//! and the optional runtime pin.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

pub const VRAM_SERIES_X_FLOOR_MIB: u64 = 14_000;
pub const DEFAULT_KEEP_LOGS: usize = 20;
pub const DEFAULT_KEEP_DUMPS: usize = 5;
pub const DEFAULT_KEEP_SNAPSHOTS: usize = 10;
pub const DARP_VERSION: &str = "v1.3.1-darp.1";
pub const RELEASES_API_URL: &str = "https://api.github.com/repos/Zackpaul15/Darp/releases/latest";
pub const RELEASES_WEB_URL: &str = "https://github.com/Zackpaul15/Darp/releases/latest";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheStatus {
    pub pipeline_blobs: usize,
    pub dstorage_mb: u64,
}

impl CacheStatus {
    /// Scans `<cache_dir>\pipelines\` (scoped blob buckets) and `<cache_dir>\dstorage\data.bin`.
    pub fn detect(cache_dir: &Path) -> Self {
        let mut pipeline_blobs = 0usize;
        let pipes = cache_dir.join("pipelines");
        if let Ok(scopes) = fs::read_dir(&pipes) {
            for scope in scopes.filter_map(Result::ok) {
                let sp = scope.path();
                if !sp.is_dir() {
                    continue;
                }
                if let Ok(buckets) = fs::read_dir(&sp) {
                    for bucket in buckets.filter_map(Result::ok) {
                        let bp = bucket.path();
                        if !bp.is_dir() {
                            continue;
                        }
                        if let Ok(files) = fs::read_dir(&bp) {
                            pipeline_blobs += files.filter_map(Result::ok).count();
                        }
                    }
                }
            }
        }
        let dstorage_mb = fs::metadata(cache_dir.join("dstorage").join("data.bin"))
            .map(|m| m.len() >> 20)
            .unwrap_or(0);
        Self { pipeline_blobs, dstorage_mb }
    }

    pub fn summary(&self) -> String {
        if self.pipeline_blobs == 0 && self.dstorage_mb == 0 {
            "Empty · shaders compile on first launch".to_owned()
        } else {
            format!("{} pipeline blobs · {} MB I/O", self.pipeline_blobs, self.dstorage_mb)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuInfo {
    pub name: String,
    pub vendor_id: u32,
    pub vram_mib: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpscalerStatus {
    pub fsr_upscaler: bool,
    pub fsr_fg: bool,
    pub dlss: bool,
}

impl UpscalerStatus {
    pub fn detect(bin_dir: &Path) -> Self {
        let fsr_dir = bin_dir.join("fsr");
        let dlss_dir = bin_dir.join("dlss");
        let fsr_upscaler = fsr_dir.join("amd_fidelityfx_loader_dx12.dll").is_file()
            && fsr_dir.join("amd_fidelityfx_upscaler_dx12.dll").is_file();
        let fsr_fg = fsr_upscaler && fsr_dir.join("amd_fidelityfx_framegeneration_dx12.dll").is_file();
        let dlss = dlss_dir.join("nvngx_dlss.dll").is_file();
        Self { fsr_upscaler, fsr_fg, dlss }
    }

    pub fn summary(&self) -> String {
        if self.fsr_fg {
            "FSR + frame generation ready".to_owned()
        } else if self.fsr_upscaler {
            "FSR upscaling ready".to_owned()
        } else if self.dlss {
            "DLSS ready".to_owned()
        } else {
            "Optional upscalers not installed".to_owned()
        }
    }
}

/// Picks `series-x` for 16 GB+ GPUs (>= 14,000 MiB dedicated VRAM), else `series-s`.
pub fn recommended_preset(vram_mib: u64) -> &'static str {
    if vram_mib >= VRAM_SERIES_X_FLOOR_MIB {
        "series-x"
    } else {
        "series-s"
    }
}

pub const RUNTIME_PIN_FILE: &str = "runtime-sha256.txt";

pub fn read_game_dir(root: &Path) -> Option<PathBuf> {
    read_path_file(root, "game-dir.txt")
}

/// Reads one folder path from a small text file in `root` (BOM, quotes and a trailing `\` removed).
fn read_path_file(root: &Path, name: &str) -> Option<PathBuf> {
    let raw = fs::read_to_string(root.join(name)).ok()?;
    let trimmed = raw
        .trim_start_matches('\u{FEFF}')
        .trim()
        .trim_matches('"')
        .trim_end_matches('\\');
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(trimmed))
}

pub fn write_game_dir(root: &Path, game_dir: &Path) -> io::Result<()> {
    let cleaned = game_dir.to_string_lossy().trim_end_matches('\\').to_owned();
    fs::write(root.join("game-dir.txt"), cleaned)
}

pub fn game_exe_path(game_dir: &Path) -> PathBuf {
    game_dir.join("game_scarlett_master.exe")
}

pub fn timestamp_slug() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!("{secs}")
}

/// Prunes files in `dir` matching `predicate`, keeping the `keep` newest by mtime.
pub fn prune_old_files(dir: &Path, keep: usize, predicate: impl Fn(&str) -> bool) -> usize {
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    let mut matched: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let path = e.path();
            if !path.is_file() {
                return None;
            }
            let name = path.file_name()?.to_string_lossy();
            if !predicate(&name) {
                return None;
            }
            let mtime = e.metadata().ok()?.modified().unwrap_or(UNIX_EPOCH);
            Some((mtime, path))
        })
        .collect();
    if matched.len() <= keep {
        return 0;
    }
    matched.sort_by(|a, b| b.0.cmp(&a.0));
    let mut removed = 0;
    for (_, path) in matched.into_iter().skip(keep) {
        if fs::remove_file(path).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub bin_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub data_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub default_game_dir: Option<PathBuf>,
}

/// Locates the Darp runtime executable inside `bin_dir`, preferring `darp-core.exe`
/// (standard release name) and falling back to `larp.exe` for existing local installs.
pub fn runtime_exe_path(bin_dir: &Path) -> Option<PathBuf> {
    for name in ["darp-core.exe", "larp.exe"] {
        let p = bin_dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

impl Layout {
    /// Resolves paths relative to `Darp.exe`'s folder.
    /// Supports both the standard release package (`bin\`, `cache\`, `data\`, `logs\`)
    /// and a `runtime\` workspace (`runtime\builds\v1.2.4-amd\`, `runtime\caches\v1.2.4-amd\`,
    /// `runtime\profiles\play\data\`, `runtime\logs\`).
    pub fn detect(root: &Path) -> Self {
        let rt = root.join("runtime");
        let rt_bin = rt.join("builds").join("v1.2.4-amd");
        if runtime_exe_path(&rt_bin).is_some() {
            let gd = root.join("game");
            return Self {
                bin_dir: rt_bin,
                cache_dir: rt.join("caches").join("v1.2.4-amd"),
                data_dir: rt.join("profiles").join("play").join("data"),
                logs_dir: rt.join("logs"),
                backups_dir: root.join("backups").join("saves"),
                default_game_dir: gd.join("game_scarlett_master.exe").is_file().then_some(gd),
            };
        }
        Self {
            bin_dir: root.join("bin"),
            cache_dir: root.join("cache"),
            data_dir: root.join("data"),
            logs_dir: root.join("logs"),
            backups_dir: root.join("backups").join("saves"),
            default_game_dir: None,
        }
    }
}

/// Whether the F10 menu's "MFG Unlocker" start option is on for any title under
/// `data_dir`: `<data_dir>\<title id>\menu_style.ini` holds `mfg_unlocker = 1`
/// (the file's last line for the key counts, as `larp run` reads it).
pub fn mfg_unlocker_chosen(data_dir: &Path) -> bool {
    let Ok(titles) = fs::read_dir(data_dir) else { return false };
    titles.flatten().any(|title| {
        let Ok(bytes) = fs::read(title.path().join("menu_style.ini")) else { return false };
        let text = match bytes.as_slice() {
            [0xFF, 0xFE, rest @ ..] => {
                let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&units)
            }
            _ => String::from_utf8_lossy(&bytes).into_owned(),
        };
        text.lines()
            .filter_map(|l| l.split_once('='))
            .filter(|(k, v)| k.trim().trim_start_matches('\u{FEFF}') == "mfg_unlocker" && !v.trim().is_empty())
            .last()
            .is_some_and(|(_, v)| v.trim() == "1")
    })
}

/// What `Darp.exe` gives the runtime as `LARP_MFG_UNLOCKER`, if anything. Upstream
/// v1.3.x loads an MFG Unlocker DLL it finds in its own folder without being asked
/// (`LARP_NO_MODS` does not gate that); `0` keeps it out. But `0` also fixes the
/// built-in unlocker off and makes `larp run` pass over the F10 menu's choice, so it
/// is given only when nobody asked for the unlocker: not when the variable is already
/// set (`inherited`, blank counts as unset), and not when the menu's option is on.
pub fn mfg_unlocker_env(inherited: Option<&std::ffi::OsStr>, data_dir: &Path) -> Option<&'static str> {
    let set_by_user = inherited.is_some_and(|v| !v.to_string_lossy().trim().is_empty());
    (!set_by_user && !mfg_unlocker_chosen(data_dir)).then_some("0")
}

pub fn prune_logs_and_dumps(logs_dir: &Path) {
    let _ = prune_old_files(logs_dir, DEFAULT_KEEP_LOGS, |n| {
        n.starts_with("play-") && n.ends_with(".log")
    });
    let _ = prune_old_files(logs_dir, DEFAULT_KEEP_DUMPS, |n| n.ends_with(".dmp"));
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

/// What one backup request did.
#[derive(Debug)]
pub struct BackupReport {
    /// `Ok(Some)` names the published snapshot; `Ok(None)` means there were no saves to copy.
    pub result: io::Result<Option<PathBuf>>,
}

impl BackupReport {
    /// One line for the launcher's status row. A failed copy is always named.
    pub fn summary(&self) -> String {
        match &self.result {
            Ok(Some(p)) => format!("Saves backed up to {}", p.display()),
            Ok(None) => "No saves found yet in data\\7952987A\\saves.".to_owned(),
            Err(e) => format!("Backup FAILED: {e}"),
        }
    }
}

/// Snapshots the entire `<data_dir>\7952987A\` folder (`saves\` + `storage\` + `settings.ini`)
/// into `<backups_root>\play-<stamp>\7952987A\` and rotates to the newest `keep` snapshots.
pub fn backup_saves(data_dir: &Path, backups_root: &Path, keep: usize) -> BackupReport {
    backup_saves_with(data_dir, backups_root, keep, copy_dir_recursive)
}

/// [`backup_saves`] with the folder copy passed in. The copy goes into
/// `<backups_root>\.partial-play-<stamp>\` and is renamed to `play-<stamp>` only once it
/// completed, so a failed or interrupted copy never shows up as a snapshot.
fn backup_saves_with(
    data_dir: &Path,
    backups_root: &Path,
    keep: usize,
    copy: impl Fn(&Path, &Path) -> io::Result<()>,
) -> BackupReport {
    BackupReport {
        result: publish_snapshot(data_dir, backups_root, keep, copy),
    }
}

fn publish_snapshot(
    data_dir: &Path,
    backups_root: &Path,
    keep: usize,
    copy: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<Option<PathBuf>> {
    // One backup at a time in this process: a second one's `.partial-*` sweep would delete the
    // first one's copy in progress, and in the same second both would pick the same name. A
    // backup that panicked does not stop later ones.
    static BACKUP_LOCK: Mutex<()> = Mutex::new(());
    let _one_at_a_time = BACKUP_LOCK.lock().unwrap_or_else(PoisonError::into_inner);

    let src = data_dir.join("7952987A");
    if !src.join("saves").is_dir() {
        return Ok(None);
    }
    fs::create_dir_all(backups_root)?;
    remove_partial_snapshots(backups_root);

    // A second backup within the same second gets `play-<stamp>-2`, … : renaming onto an
    // existing snapshot fails on Windows, and the earlier snapshot must stay as it is.
    let stamp = timestamp_slug();
    let name = std::iter::once(format!("play-{stamp}"))
        .chain((2u32..).map(|n| format!("play-{stamp}-{n}")))
        .find(|n| !backups_root.join(n).exists())
        .expect("an unbounded name sequence has a free name");
    let partial = backups_root.join(format!(".partial-{name}"));
    let snap_dir = backups_root.join(&name);
    if let Err(e) =
        copy(&src, &partial.join("7952987A")).and_then(|()| fs::rename(&partial, &snap_dir))
    {
        let _ = fs::remove_dir_all(&partial);
        return Err(e);
    }

    // Rotate old snapshots; the one just published is always kept.
    for old in completed_snapshots(backups_root)
        .into_iter()
        .filter(|p| *p != snap_dir)
        .skip(keep.saturating_sub(1))
    {
        let _ = fs::remove_dir_all(old);
    }
    Ok(Some(snap_dir))
}

/// Removes copies a killed or failed backup left behind (`.partial-*` folders).
fn remove_partial_snapshots(backups_root: &Path) {
    let Ok(entries) = fs::read_dir(backups_root) else {
        return;
    };
    for e in entries.filter_map(Result::ok) {
        let p = e.path();
        if p.is_dir() && e.file_name().to_string_lossy().starts_with(".partial-") {
            let _ = fs::remove_dir_all(p);
        }
    }
}

/// The finished snapshots in `backups_root` (folders named `play-*`), newest first.
pub fn completed_snapshots(backups_root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(backups_root) else {
        return Vec::new();
    };
    let mut snaps: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let p = e.path();
            if !p.is_dir() || !e.file_name().to_string_lossy().starts_with("play-") {
                return None;
            }
            let mtime = e.metadata().ok()?.modified().unwrap_or(UNIX_EPOCH);
            Some((mtime, p))
        })
        .collect();
    snaps.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    snaps.into_iter().map(|(_, p)| p).collect()
}

/// The pinned SHA-256 from `runtime-sha256.txt` beside `Darp.exe`: `Ok(None)` when there is no
/// pin file, `Err` when the file is there but does not hold a 64-digit hex hash.
pub fn read_runtime_pin(root: &Path) -> Result<Option<String>, String> {
    let path = root.join(RUNTIME_PIN_FILE);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Launch blocked: cannot read {RUNTIME_PIN_FILE}: {e}")),
    };
    let token = raw
        .trim_start_matches('\u{FEFF}')
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(Some(token))
    } else {
        Err(format!("Launch blocked: {RUNTIME_PIN_FILE} does not start with a 64-digit SHA-256."))
    }
}

/// Refuses a runtime exe that is not the pinned one. With no pin file every exe passes.
pub fn check_runtime_pin(root: &Path, runtime_exe: &Path) -> Result<(), String> {
    let Some(pinned) = read_runtime_pin(root)? else {
        return Ok(());
    };
    let found = crate::hash::sha256_file_hex(runtime_exe)
        .map_err(|e| format!("Launch blocked: cannot hash {}: {e}", runtime_exe.display()))?;
    if found == pinned {
        Ok(())
    } else {
        Err(format!(
            "Launch blocked: runtime is {}… but {RUNTIME_PIN_FILE} pins {}…. The build folder changed without a promotion.",
            &found[..8],
            &pinned[..8]
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recommended_preset_matches_14gib_threshold() {
        assert_eq!(recommended_preset(8_192), "series-s");
        assert_eq!(recommended_preset(12_224), "series-s");
        assert_eq!(recommended_preset(14_000), "series-x");
        assert_eq!(recommended_preset(16_304), "series-x");
    }

    #[test]
    fn upscaler_status_detects_fsr_dlls_only_in_fsr_subfolder() {
        let dir = std::env::temp_dir().join(format!("darp-launcher-fsr-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let fsr = dir.join("fsr");
        fs::create_dir_all(&fsr).unwrap();
        assert!(!UpscalerStatus::detect(&dir).fsr_upscaler);

        fs::write(fsr.join("amd_fidelityfx_loader_dx12.dll"), b"").unwrap();
        fs::write(fsr.join("amd_fidelityfx_upscaler_dx12.dll"), b"").unwrap();
        let s1 = UpscalerStatus::detect(&dir);
        assert!(s1.fsr_upscaler && !s1.fsr_fg);

        fs::write(fsr.join("amd_fidelityfx_framegeneration_dx12.dll"), b"").unwrap();
        let s2 = UpscalerStatus::detect(&dir);
        assert!(s2.fsr_upscaler && s2.fsr_fg);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_save_folder_copies_saves_and_settings_together() {
        let dir = std::env::temp_dir().join(format!("darp-launcher-bak-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let title = dir.join("data").join("7952987A");
        fs::create_dir_all(title.join("saves")).unwrap();
        fs::create_dir_all(title.join("storage")).unwrap();
        fs::write(title.join("saves").join("slot0.sav"), b"save").unwrap();
        fs::write(title.join("storage").join("index.bin"), b"idx").unwrap();
        fs::write(title.join("settings.ini"), b"frame_rate = 30").unwrap();

        let snap = backup_saves(&dir.join("data"), &dir.join("backups").join("saves"), 5)
            .result
            .unwrap()
            .expect("snapshot created");
        assert!(snap.join("7952987A").join("saves").join("slot0.sav").is_file());
        assert!(snap.join("7952987A").join("storage").join("index.bin").is_file());
        assert!(snap.join("7952987A").join("settings.ini").is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("darp-launcher-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_profile(dir: &Path) -> PathBuf {
        let title = dir.join("data").join("7952987A");
        fs::create_dir_all(title.join("saves")).unwrap();
        fs::write(title.join("saves").join("slot0.sav"), b"save").unwrap();
        fs::write(title.join("settings.ini"), b"frame_rate = 30").unwrap();
        dir.join("data")
    }

    /// Writes one file into `dst`, then fails as a full disk would.
    fn failing_copy(_src: &Path, dst: &Path) -> io::Result<()> {
        fs::create_dir_all(dst)?;
        fs::write(dst.join("half.sav"), b"half")?;
        Err(io::Error::other("disk full"))
    }

    #[test]
    fn successful_backup_reports_where_it_went() {
        let dir = scratch("bak-ok");
        let data = fake_profile(&dir);
        let report = backup_saves(&data, &dir.join("a"), 5);
        let snap = report.result.as_ref().unwrap().clone().expect("snapshot");
        assert_eq!(
            report.summary(),
            format!("Saves backed up to {}", snap.display())
        );
        assert_eq!(completed_snapshots(&dir.join("a")), vec![snap]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_saves_yet_is_reported_and_nothing_is_written() {
        let dir = scratch("bak-none");
        let root = dir.join("a");
        let report = backup_saves(&dir.join("data"), &root, 5);
        assert!(matches!(report.result, Ok(None)));
        assert_eq!(
            report.summary(),
            "No saves found yet in data\\7952987A\\saves."
        );
        assert!(!root.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_copy_leaves_no_snapshot_and_reports() {
        let dir = scratch("bak-fail");
        let data = fake_profile(&dir);
        let root = dir.join("a");
        let r = backup_saves_with(&data, &root, 10, failing_copy);
        assert!(r.result.is_err());
        assert!(completed_snapshots(&root).is_empty());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0); // partial removed
        assert!(r.summary().starts_with("Backup FAILED:"), "{}", r.summary());
        assert!(r.summary().contains("disk full"), "{}", r.summary());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn retry_after_failure_publishes_one_snapshot() {
        let dir = scratch("bak-retry");
        let data = fake_profile(&dir);
        let root = dir.join("a");
        assert!(
            backup_saves_with(&data, &root, 10, failing_copy)
                .result
                .is_err()
        );
        let snap = backup_saves(&data, &root, 10)
            .result
            .unwrap()
            .expect("snapshot");
        let snaps = completed_snapshots(&root);
        assert_eq!(snaps, vec![snap.clone()]);
        assert!(
            snap.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("play-")
        );
        assert!(
            snap.join("7952987A")
                .join("saves")
                .join("slot0.sav")
                .is_file()
        );
        assert!(!snap.join("7952987A").join("half.sav").exists());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_partial_is_removed_and_not_counted() {
        let dir = scratch("bak-stale");
        let data = fake_profile(&dir);
        let root = dir.join("a");
        let stale = root.join(".partial-play-1");
        fs::create_dir_all(&stale).unwrap();
        fs::write(stale.join("half.sav"), b"half").unwrap();
        for i in 1..=10 {
            let old = root.join(format!("play-{i}"));
            fs::create_dir_all(&old).unwrap();
            fs::write(old.join("slot0.sav"), b"old").unwrap();
        }
        assert_eq!(completed_snapshots(&root).len(), 10); // the partial is not one of them

        let new = backup_saves(&data, &root, 10)
            .result
            .unwrap()
            .expect("snapshot");
        assert!(!stale.exists());
        let snaps = completed_snapshots(&root);
        assert_eq!(snaps.len(), 10); // oldest completed dropped, new one kept
        assert!(snaps.contains(&new));
        assert!(snaps.iter().all(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("play-")
        }));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn layout_has_no_mirror_and_ignores_backup_mirror_txt() {
        let dir = scratch("bak-nomirror");
        let root = dir.join("root");
        let other = dir.join("vault");
        fs::create_dir_all(&other).unwrap();
        fake_profile(&root);
        fs::write(
            root.join("backup-mirror.txt"),
            other.to_string_lossy().as_bytes(),
        )
        .unwrap();

        let layout = Layout::detect(&root);
        assert_eq!(layout.backups_dir, root.join("backups").join("saves"));
        let report = backup_saves(
            &layout.data_dir,
            &layout.backups_dir,
            DEFAULT_KEEP_SNAPSHOTS,
        );
        assert!(report.result.unwrap().is_some());
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_backup_in_the_same_second_keeps_the_first() {
        let dir = scratch("bak-same-second");
        let data = fake_profile(&dir);
        let root = dir.join("a");
        // Hold both the current and the next second's names, so the backup below
        // meets an existing snapshot of its own name even across a second boundary.
        let now: u64 = timestamp_slug().parse().unwrap();
        let held: Vec<PathBuf> = [now, now + 1]
            .iter()
            .map(|s| root.join(format!("play-{s}")))
            .collect();
        for h in &held {
            fs::create_dir_all(h).unwrap();
            fs::write(h.join("earlier.sav"), b"earlier").unwrap();
        }

        let new = backup_saves(&data, &root, 10)
            .result
            .expect("backup succeeds")
            .expect("snapshot");
        assert!(!held.contains(&new));
        for h in &held {
            assert!(h.join("earlier.sav").is_file());
            assert!(!h.join("7952987A").exists());
        }
        assert_eq!(completed_snapshots(&root).len(), 3);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_backup_started_during_another_never_breaks_it() {
        let dir = scratch("bak-overlap");
        let data = fake_profile(&dir);
        let root = dir.join("a");
        let second = std::cell::RefCell::new(None);
        // Copies `saves\`, starts a second backup on another thread (as the Backup button can
        // while the post-game backup runs), waits, then copies the rest one folder level at a
        // time, as `copy_dir_recursive` does.
        let copy = |src: &Path, dst: &Path| -> io::Result<()> {
            fs::create_dir_all(dst.join("saves"))?;
            fs::copy(
                src.join("saves").join("slot0.sav"),
                dst.join("saves").join("slot0.sav"),
            )?;
            let (d, r) = (data.clone(), root.clone());
            *second.borrow_mut() = Some(std::thread::spawn(move || backup_saves(&d, &r, 10)));
            std::thread::sleep(std::time::Duration::from_millis(300));
            fs::create_dir_all(dst)?;
            fs::copy(src.join("settings.ini"), dst.join("settings.ini"))?;
            Ok(())
        };

        let first = backup_saves_with(&data, &root, 10, copy)
            .result
            .expect("first backup succeeds")
            .expect("first snapshot");
        let handle = second.borrow_mut().take().expect("second backup started");
        let other = handle
            .join()
            .unwrap()
            .result
            .expect("second backup succeeds")
            .expect("second snapshot");
        assert_ne!(first, other);
        for snap in [&first, &other] {
            let title = snap.join("7952987A");
            assert!(
                title.join("saves").join("slot0.sav").is_file(),
                "{}",
                snap.display()
            );
            assert!(title.join("settings.ini").is_file(), "{}", snap.display());
        }
        assert_eq!(completed_snapshots(&root).len(), 2);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2); // no partial left
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_backup_that_panicked_does_not_stop_the_next() {
        let dir = scratch("bak-panic");
        let data = fake_profile(&dir);
        let root = dir.join("a");
        let panicked = std::panic::catch_unwind(|| {
            backup_saves_with(&data, &root, 10, |_: &Path, dst: &Path| -> io::Result<()> {
                fs::create_dir_all(dst)?;
                panic!("copy panicked");
            })
        });
        assert!(panicked.is_err());

        let snap = backup_saves(&data, &root, 10)
            .result
            .expect("backup after a panic succeeds")
            .expect("snapshot");
        assert_eq!(completed_snapshots(&root), vec![snap]);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1); // the panicked partial is swept
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn runtime_pin_passes_a_match_and_blocks_everything_else() {
        let dir = scratch("pin");
        let exe = dir.join("larp.exe");
        fs::write(&exe, b"abc").unwrap();
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

        // No pin file: nothing is checked.
        assert_eq!(check_runtime_pin(&dir, &exe), Ok(()));

        // A match, in upper case and with trailing text, passes.
        fs::write(dir.join(RUNTIME_PIN_FILE), format!("{}  larp.exe\r\n", abc.to_uppercase())).unwrap();
        assert_eq!(check_runtime_pin(&dir, &exe), Ok(()));

        // The exe changes under the pin: blocked, naming both hashes.
        fs::write(&exe, b"abd").unwrap();
        let err = check_runtime_pin(&dir, &exe).unwrap_err();
        assert!(err.contains("Launch blocked") && err.contains("ba7816bf"), "{err}");

        // A pin that is not a hash blocks too.
        fs::write(dir.join(RUNTIME_PIN_FILE), "not a hash").unwrap();
        assert!(check_runtime_pin(&dir, &exe).unwrap_err().contains("64-digit"));

        // A pinned exe that is missing blocks.
        fs::write(dir.join(RUNTIME_PIN_FILE), abc).unwrap();
        assert!(check_runtime_pin(&dir, &dir.join("gone.exe")).unwrap_err().contains("cannot hash"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_status_counts_scoped_blobs_and_dstorage_size() {
        let dir = std::env::temp_dir().join(format!("darp-launcher-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let bucket = dir.join("pipelines").join("amd-1002-test").join("0a");
        fs::create_dir_all(&bucket).unwrap();
        fs::write(bucket.join("a.blob"), b"123").unwrap();
        fs::write(bucket.join("b.blob"), b"456").unwrap();
        let ds = dir.join("dstorage");
        fs::create_dir_all(&ds).unwrap();
        fs::write(ds.join("data.bin"), vec![0u8; 2 << 20]).unwrap();

        let status = CacheStatus::detect(&dir);
        assert_eq!(status.pipeline_blobs, 2);
        assert_eq!(status.dstorage_mb, 2);
        assert!(status.summary().contains("2 pipeline blobs"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mfg_unlocker_is_kept_out_unless_someone_asked_for_it() {
        let dir = std::env::temp_dir().join(format!("darp-launcher-mfg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let title = dir.join("7952987A");
        fs::create_dir_all(&title).unwrap();
        let off = std::ffi::OsStr::new("0");
        let blank = std::ffi::OsStr::new("  ");

        // No data folder, no menu file, or the key absent: nobody asked.
        assert_eq!(mfg_unlocker_env(None, &dir.join("missing")), Some("0"));
        assert_eq!(mfg_unlocker_env(None, &dir), Some("0"));
        fs::write(title.join("menu_style.ini"), "perf_overlay = full\nprompts = xbox\n").unwrap();
        assert_eq!(mfg_unlocker_env(None, &dir), Some("0"));
        assert_eq!(mfg_unlocker_env(Some(blank), &dir), Some("0"));

        // The F10 menu's option is on: the choice is left to `larp run`.
        fs::write(title.join("menu_style.ini"), "prompts = xbox\r\nmfg_unlocker = 1\r\n").unwrap();
        assert!(mfg_unlocker_chosen(&dir));
        assert_eq!(mfg_unlocker_env(None, &dir), None);

        // The file's last line for the key counts.
        fs::write(title.join("menu_style.ini"), "mfg_unlocker = 1\nmfg_unlocker = 0\n").unwrap();
        assert_eq!(mfg_unlocker_env(None, &dir), Some("0"));

        // A file saved as UTF-16 with a byte order mark is read too.
        let mut wide = vec![0xFF, 0xFE];
        wide.extend("mfg_unlocker = 1\r\n".encode_utf16().flat_map(u16::to_le_bytes));
        fs::write(title.join("menu_style.ini"), wide).unwrap();
        assert!(mfg_unlocker_chosen(&dir));

        // A variable the user set themselves is never replaced.
        fs::write(title.join("menu_style.ini"), "prompts = xbox\n").unwrap();
        assert_eq!(mfg_unlocker_env(Some(off), &dir), None);

        let _ = fs::remove_dir_all(&dir);
    }
}
