//! Zero-config first-run AMD Radeon auto-tuner for `settings.ini`.
//!
//! Runs only when `settings.ini` does not yet exist (`ErrorKind::NotFound`), so
//! user edits in `settings.ini` or the F10 menu are never overwritten.

use std::path::PathBuf;

use larp_game::settings::Page;

const AMD_VENDOR_ID: u32 = 0x1002;
/// 16 GB cards report ~15,300–16,300 MiB dedicated VRAM (`series-x`, dedicated alias pool).
const VRAM_16GB_FLOOR_MIB: u64 = 14_000;
/// 12 GB cards report ~11,500–12,250 MiB dedicated VRAM (`series-s`, shared alias pool).
const VRAM_12GB_FLOOR_MIB: u64 = 11_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct HardwareProfile {
    pub vendor_id: u32,
    pub vram_mib: u64,
    pub display_w: u32,
    pub display_h: u32,
    pub fsr_upscaler_dll: bool,
    pub fsr_fg_dll: bool,
}

/// Computes recommended initial `settings.ini` overrides for AMD Radeon GPUs.
/// Returns an empty list on non-AMD GPUs so stock defaults stay untouched.
///
/// VRAM tiers match `Darp-Play.bat` (`series-x` >= 14 GiB) and `cardmem::SHARE_UNDER` (< 13 GiB):
/// - >= 14,000 MiB (16 GB+): 1440p, FSR Quality + 2x FG
/// - 11,000..13,999 MiB (12 GB): 1440p, FSR Balanced + 2x FG
/// - < 11,000 MiB (8–10 GB): 1080p, `texture_detail = 1 level down`, FSR Balanced + 2x FG
pub(super) fn recommend(hw: &HardwareProfile) -> Vec<(&'static str, &'static str)> {
    if hw.vendor_id != AMD_VENDOR_ID {
        return Vec::new();
    }
    let mut out: Vec<(&'static str, &'static str)> = Vec::new();
    let vram_16gb = hw.vram_mib >= VRAM_16GB_FLOOR_MIB;
    let vram_12gb = hw.vram_mib >= VRAM_12GB_FLOOR_MIB;

    let res = if !vram_12gb {
        if hw.display_w >= 1920 && hw.display_h >= 1080 {
            "1920x1080"
        } else {
            "1280x720"
        }
    } else if hw.display_w >= 2560 && hw.display_h >= 1440 {
        "2560x1440"
    } else if hw.display_w >= 1920 && hw.display_h >= 1080 {
        "1920x1080"
    } else {
        "1280x720"
    };
    out.push(("resolution", res));
    out.push(("frame_rate", "30"));

    if !vram_12gb {
        out.push(("texture_detail", "1 level down"));
    }

    if hw.fsr_upscaler_dll {
        out.push(("upscaler", "fsr"));
        out.push(("upscaler_mode", if vram_16gb { "quality" } else { "balanced" }));
        if hw.fsr_fg_dll {
            out.push(("frame_generation", "2x"));
            out.push(("frame_generator", "fsr"));
        }
    }

    out
}

fn fsr_dlls_present() -> (bool, bool) {
    // Matches `larp_gpu::ffx` search order: only `LARP_FSR_PATH` and `<exe_dir>/fsr/`
    // (never bare `<exe_dir>`, which `ffx.rs` does not load from).
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("LARP_FSR_PATH") {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            dirs.push(PathBuf::from(trimmed));
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        dirs.push(dir.join("fsr"));
    }
    let has = |name: &str| dirs.iter().any(|d| d.join(name).is_file());
    let upscaler = has("amd_fidelityfx_loader_dx12.dll") && has("amd_fidelityfx_upscaler_dx12.dll");
    let fg = upscaler && has("amd_fidelityfx_framegeneration_dx12.dll");
    (upscaler, fg)
}

fn primary_display_size() -> (u32, u32) {
    // SAFETY: read-only Win32 display metrics.
    unsafe {
        let w = windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows_sys::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
        );
        let h = windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
        );
        (w.max(0) as u32, h.max(0) as u32)
    }
}

fn probe_hardware() -> Option<HardwareProfile> {
    let (vendor_id, vram_mib) = larp_gpu::probe_primary_adapter()?;
    let (display_w, display_h) = primary_display_size();
    let (fsr_upscaler_dll, fsr_fg_dll) = fsr_dlls_present();
    Some(HardwareProfile {
        vendor_id,
        vram_mib,
        display_w,
        display_h,
        fsr_upscaler_dll,
        fsr_fg_dll,
    })
}

/// Builds the initial `settings.ini` text, applying AMD hardware auto-tuning
/// on top of stock defaults when an AMD GPU is detected.
pub(super) fn first_run_text() -> (String, Vec<(&'static str, &'static str)>) {
    let base = super::file::default_text();
    let Some(hw) = probe_hardware() else {
        return (base, Vec::new());
    };
    let picks = recommend(&hw);
    if picks.is_empty() {
        return (base, picks);
    }
    let mut parsed = super::file::File::parse(&base);
    for &(k, v) in &picks {
        parsed.set(k, v, Page::Picture);
    }
    (parsed.text(), picks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amd_16gb_1440p_with_fsr_enables_quality_and_2x_fg() {
        let hw = HardwareProfile {
            vendor_id: AMD_VENDOR_ID,
            vram_mib: 16_304,
            display_w: 2560,
            display_h: 1440,
            fsr_upscaler_dll: true,
            fsr_fg_dll: true,
        };
        let picks = recommend(&hw);
        assert_eq!(
            picks,
            vec![
                ("resolution", "2560x1440"),
                ("frame_rate", "30"),
                ("upscaler", "fsr"),
                ("upscaler_mode", "quality"),
                ("frame_generation", "2x"),
                ("frame_generator", "fsr"),
            ]
        );
    }

    #[test]
    fn amd_12gb_1440p_with_fsr_uses_balanced_for_series_s_headroom() {
        let hw = HardwareProfile {
            vendor_id: AMD_VENDOR_ID,
            vram_mib: 12_224,
            display_w: 2560,
            display_h: 1440,
            fsr_upscaler_dll: true,
            fsr_fg_dll: true,
        };
        assert_eq!(
            recommend(&hw),
            vec![
                ("resolution", "2560x1440"),
                ("frame_rate", "30"),
                ("upscaler", "fsr"),
                ("upscaler_mode", "balanced"),
                ("frame_generation", "2x"),
                ("frame_generator", "fsr"),
            ]
        );
    }

    #[test]
    fn amd_8gb_1440p_with_fsr_clamps_1080p_balanced_and_lowers_textures() {
        let hw = HardwareProfile {
            vendor_id: AMD_VENDOR_ID,
            vram_mib: 8_160,
            display_w: 2560,
            display_h: 1440,
            fsr_upscaler_dll: true,
            fsr_fg_dll: true,
        };
        let picks = recommend(&hw);
        assert_eq!(
            picks,
            vec![
                ("resolution", "1920x1080"),
                ("frame_rate", "30"),
                ("texture_detail", "1 level down"),
                ("upscaler", "fsr"),
                ("upscaler_mode", "balanced"),
                ("frame_generation", "2x"),
                ("frame_generator", "fsr"),
            ]
        );
    }

    #[test]
    fn amd_without_fsr_dlls_skips_upscaler_and_fg() {
        let hw = HardwareProfile {
            vendor_id: AMD_VENDOR_ID,
            vram_mib: 16_304,
            display_w: 3840,
            display_h: 2160,
            fsr_upscaler_dll: false,
            fsr_fg_dll: false,
        };
        assert_eq!(
            recommend(&hw),
            vec![("resolution", "2560x1440"), ("frame_rate", "30")]
        );
    }

    #[test]
    fn non_amd_gpu_leaves_stock_defaults_untouched() {
        let hw = HardwareProfile {
            vendor_id: 0x10de,
            vram_mib: 24_576,
            display_w: 3840,
            display_h: 2160,
            fsr_upscaler_dll: true,
            fsr_fg_dll: true,
        };
        assert!(recommend(&hw).is_empty());
    }
}
