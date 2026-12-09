//! Pure, unit-tested launcher logic for `Darp.exe`:
//! VRAM preset selection, FSR/DLSS DLL detection, game-dir validation,
//! log/minidump retention, and rotating save snapshots.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const VRAM_SERIES_X_FLOOR_MIB: u64 = 14_000;
pub const DEFAULT_KEEP_LOGS: usize = 20;
pub const DEFAULT_KEEP_DUMPS: usize = 5;
pub const DEFAULT_KEEP_SNAPSHOTS: usize = 10;
pub const DARP_VERSION: &str = "v1.2.4-darp.4";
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
            "Empty (first launch compiles pipelines once)".to_owned()
        } else {
            format!("{} pipeline blobs  |  DStorage: {} MB", self.pipeline_blobs, self.dstorage_mb)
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
            "FSR 4.0/3.1 Upscaler + Frame Gen Ready (bin\\fsr\\)".to_owned()
        } else if self.fsr_upscaler {
            "FSR Upscaler Ready (drop framegeneration DLL in bin\\fsr\\ for 2x FG)".to_owned()
        } else if self.dlss {
            "NVIDIA DLSS Ready (bin\\dlss\\)".to_owned()
        } else {
            "Not installed — click Install FSR 4 for 1-click AMD FSR 4.0/3.1 setup (or play now)".to_owned()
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

pub fn read_game_dir(root: &Path) -> Option<PathBuf> {
    let raw = fs::read_to_string(root.join("game-dir.txt")).ok()?;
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

/// Snapshots the entire `<data_dir>\7952987A\` folder (`saves\` + `storage\` + `settings.ini`)
/// into `<backups_root>\play-<ts>\7952987A\` and rotates to the newest `keep` snapshots.
pub fn backup_save_folder(data_dir: &Path, backups_root: &Path, keep: usize) -> io::Result<Option<PathBuf>> {
    let src = data_dir.join("7952987A");
    if !src.join("saves").is_dir() {
        return Ok(None);
    }
    fs::create_dir_all(backups_root)?;
    let snap_dir = backups_root.join(format!("play-{}", timestamp_slug()));
    let dst = snap_dir.join("7952987A");
    copy_dir_recursive(&src, &dst)?;

    // Rotate old snapshot directories
    if let Ok(entries) = fs::read_dir(backups_root) {
        let mut snaps: Vec<(SystemTime, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter_map(|e| {
                let p = e.path();
                if !p.is_dir() {
                    return None;
                }
                let name = p.file_name()?.to_string_lossy();
                if !name.starts_with("play-") {
                    return None;
                }
                let mtime = e.metadata().ok()?.modified().unwrap_or(UNIX_EPOCH);
                Some((mtime, p))
            })
            .collect();
        if snaps.len() > keep {
            snaps.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, old) in snaps.into_iter().skip(keep) {
                let _ = fs::remove_dir_all(old);
            }
        }
    }
    Ok(Some(snap_dir))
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

        let snap = backup_save_folder(&dir.join("data"), &dir.join("backups").join("saves"), 5)
            .unwrap()
            .expect("snapshot created");
        assert!(snap.join("7952987A").join("saves").join("slot0.sav").is_file());
        assert!(snap.join("7952987A").join("storage").join("index.bin").is_file());
        assert!(snap.join("7952987A").join("settings.ini").is_file());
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
}
