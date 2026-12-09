//! Royal Purple dark-glass theme palette and telemetry snapshot shared across all F9 HUD sizes
//! (`Small` / `Medium` / `Full`).

use super::super::perf::Size;

// ── Unified Royal Purple Dark-Glass Palette (sRGB 0..255) ───────────────────
/// Deep midnight-violet dark-glass card body.
pub(super) const CARD_BG: [u8; 3] = [13, 9, 24];
/// Slightly brighter violet header strip at the top of each card.
pub(super) const CARD_HDR: [u8; 3] = [25, 16, 48];
/// Crisp Royal Purple outer border.
pub(super) const CARD_BORDER: [u8; 3] = [147, 51, 234];
/// Soft lavender inner highlight along the card border.
pub(super) const CARD_GLOW: [u8; 3] = [168, 85, 247];
/// Header divider line.
pub(super) const CARD_DIVIDER: [u8; 3] = [109, 40, 217];
/// Recessed FPS badge background and border inside Frame Telemetry.
pub(super) const BADGE_BG: [u8; 3] = [22, 14, 42];
pub(super) const BADGE_BORDER: [u8; 3] = [168, 85, 247];
/// Bar graph well background.
pub(super) const GRAPH_BG: [u8; 3] = [18, 12, 34];

// Text & status tones
pub(super) const P_WHITE: [u8; 3] = [245, 243, 255];
pub(super) const P_LABEL: [u8; 3] = [172, 156, 206];
pub(super) const P_TITLE: [u8; 3] = [196, 140, 255];
pub(super) const P_ACCENT: [u8; 3] = [192, 132, 252];
pub(super) const P_BAR: [u8; 3] = [168, 85, 247];
pub(super) const P_BAR_CAP: [u8; 3] = [216, 180, 254];
pub(super) const P_GREEN: [u8; 3] = [74, 222, 128];
pub(super) const P_AMBER: [u8; 3] = [251, 191, 36];
pub(super) const P_PINK: [u8; 3] = [244, 114, 182];
pub(super) const P_FPS_TAG: [u8; 3] = [232, 121, 249];

/// Computes dark-glass card body alpha from the F10 `panel_opacity` slider (0..1).
/// At the default 50% setting this yields ~0.76 for crisp dark-glass legibility.
pub(super) fn glass_alpha(opacity: f32) -> f32 {
    (0.56 + 0.36 * opacity.clamp(0.0, 1.0)).clamp(0.42, 0.94)
}

/// One memory pool slice in the VRAM allocation bar and breakdown list.
#[derive(Clone)]
pub(super) struct PoolEntry {
    pub(super) name: String,
    pub(super) bytes: u64,
    pub(super) color: [u8; 3],
    pub(super) dim_name: bool,
}

/// Card VRAM breakdown captured at snapshot time.
#[derive(Clone, Default)]
pub(super) struct VramSnapshot {
    pub(super) available: bool,
    pub(super) used: u64,
    pub(super) target: u64,
    pub(super) budget: u64,
    pub(super) shared_used: u64,
    pub(super) shared_budget: u64,
    pub(super) bar_scale: u64,
    pub(super) bar_segments: Vec<(u64, [u8; 3])>,
    pub(super) rows: Vec<PoolEntry>,
}

/// The figures a painted panel is drawn from, captured on a steady cadence.
#[derive(Clone)]
pub(super) struct Snapshot {
    pub(super) size: Size,
    /// Title frame rate, frame time, and 1% / 0.1% / longest ms over the last minute.
    pub(super) fps: f64,
    pub(super) frame_ms: f64,
    pub(super) low1_fps: f64,
    pub(super) low1_ms: f32,
    pub(super) low01_ms: f32,
    pub(super) longest_ms: f32,
    /// Frame generation: frames shown per title frame (0: off), AMD flag, and label.
    pub(super) generation: (u32, bool),
    pub(super) fg_name: &'static str,
    /// The frames per second presented to the display (generated frames included).
    pub(super) screen_fps: f64,
    /// Whether at least 100 frames have been counted for 1% / 0.1% lows.
    pub(super) counted: bool,
    pub(super) height: u32,
    /// Recent frame times (ms) for the bar graph, oldest first.
    pub(super) bars_ms: Vec<f32>,
    /// GPU busy percent and title-memory MB copied per frame (NaN if unavailable).
    pub(super) gpu_busy: f32,
    pub(super) gpu_copied_mb: f32,
    /// Process Working Set, Private Commit, system physical RAM (avail, total), host pools.
    pub(super) ram_ws: u64,
    pub(super) ram_commit: u64,
    pub(super) phys_ram: Option<(u64, u64)>,
    pub(super) host_pools: u64,
    /// Card VRAM breakdown.
    pub(super) vram: VramSnapshot,
    /// Host pipelines: total (made + loaded), currently compiling, waiting in queue.
    pub(super) pipelines_total: u64,
    pub(super) pipelines_making: u64,
    pub(super) pipelines_waiting: u64,
    /// System & pipeline metadata for Full mode.
    pub(super) cpu: String,
    pub(super) gpu: String,
    pub(super) session: String,
    pub(super) upscaler: Option<(String, [u32; 2], [u32; 2])>,
    pub(super) profile: String,
}
