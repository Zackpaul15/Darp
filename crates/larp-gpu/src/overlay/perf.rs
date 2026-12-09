//! The performance panel, in a corner of the output: the title's frame rate and frame time over
//! the last second (with the rate frame generation presents at, while it runs, in brackets after
//! the title's) and a graph of the last frames' times, the same pair for the slowest hundredth and
//! thousandth of the last minute's frames and for its longest frame, how busy the card is and what
//! a frame copies, the process's and the card's memory (the card's as use / the limit of the kept
//! textures / budget), what of the card's memory each of the layer's pools holds
//! (`crate::hostmem`), and the host pipelines made and being made. F9 (`larp_hle`'s gameinput)
//! goes through its sizes: small (one line painted by [`super::painted`]: the rate, the frame time
//! and the 1 % low), medium (this panel, as text) and off. Shown from the start with
//! `LARP_PERF_OVERLAY` (`mini`, or `1` or `medium`). The settings menu, in the middle, shows
//! beside it.
//!
//! Hidden, a present reads one atomic here (and, at most every 50 ms, F9: [`poll_key`]). Shown, each of the title's frames at the host's present
//! notes its time ([`frame`]), and four times a second the panel is made anew from counts kept
//! elsewhere: atomics, the frame line's per-second figures ([`second`]) and the system's memory
//! queries; no lock of the submission path is taken.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// The panel's size: off, small, medium or full (hardware & active settings).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Off = 0,
    Small = 1,
    Medium = 2,
    Full = 3,
}

impl Size {
    pub fn of(n: u32) -> Size {
        match n % 4 {
            1 => Size::Small,
            2 => Size::Medium,
            3 => Size::Full,
            _ => Size::Off,
        }
    }
}

/// Compact hardware & active upscaler metadata displayed in [`Size::Full`].
static ADAPTER_LABEL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
static CPU_LABEL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
static SESSION_START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
static UPSCALER_INFO: std::sync::Mutex<Option<(String, [u32; 2], [u32; 2])>> = std::sync::Mutex::new(None);

pub(super) fn session_elapsed() -> String {
    let secs = SESSION_START.get_or_init(std::time::Instant::now).elapsed().as_secs();
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

/// Reads the CPU brand string once via x86_64 CPUID leaves `0x80000002..=0x80000004`
/// and trims vendor/core-count boilerplate for compact display in [`Size::Full`].
pub(super) fn cpu_label() -> &'static str {
    CPU_LABEL.get_or_init(|| {
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::__cpuid;
            let max_ext = __cpuid(0x8000_0000).eax;
            if max_ext >= 0x8000_0004 {
                let mut bytes = [0u8; 48];
                for (i, leaf) in [0x8000_0002u32, 0x8000_0003, 0x8000_0004].into_iter().enumerate() {
                    let r = __cpuid(leaf);
                    let base = i * 16;
                    bytes[base..base + 4].copy_from_slice(&r.eax.to_le_bytes());
                    bytes[base + 4..base + 8].copy_from_slice(&r.ebx.to_le_bytes());
                    bytes[base + 8..base + 12].copy_from_slice(&r.ecx.to_le_bytes());
                    bytes[base + 12..base + 16].copy_from_slice(&r.edx.to_le_bytes());
                }
                let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                let raw = String::from_utf8_lossy(&bytes[..end]);
                let mut s = raw.split_whitespace().collect::<Vec<_>>().join(" ");
                for prefix in ["AMD ", "Intel(R) Core(TM) ", "Intel(R) "] {
                    if let Some(rest) = s.strip_prefix(prefix) {
                        s = rest.to_owned();
                    }
                }
                if let Some(idx) = s.find("-Core Processor") {
                    if let Some(sp) = s[..idx].rfind(' ') {
                        s.truncate(sp);
                    }
                }
                if let Some(rest) = s.strip_suffix(" Processor") {
                    s = rest.to_owned();
                }
                if !s.is_empty() {
                    return s;
                }
            }
        }
        "x86_64 CPU".to_owned()
    })
}

/// Records the selected render adapter name and optional AMD RDNA generation once.
pub(crate) fn set_adapter(name: &str, amd_gen: Option<&str>) {
    let _ = SESSION_START.get_or_init(std::time::Instant::now);
    let short = name
        .trim()
        .trim_start_matches("AMD Radeon ")
        .trim_start_matches("NVIDIA GeForce ")
        .trim_start_matches("Intel(R) ");
    let label = match amd_gen {
        Some(g) => {
            // Keep it compact: "RDNA 4 (RX 9000)" -> "RDNA 4"
            let tag = g.split(" (").next().unwrap_or(g);
            format!("{short} [{tag}]")
        }
        None => short.to_owned(),
    };
    let _ = ADAPTER_LABEL.set(label);
}

/// Records active upscaler name/version and render/output dimensions for [`Size::Full`].
pub(crate) fn set_upscaler(name: &str, version: Option<&str>, render: [u32; 2], output: [u32; 2]) {
    let label = match version.filter(|v| !v.is_empty() && *v != "?") {
        Some(v) => format!("{name} {v}"),
        None => name.to_owned(),
    };
    *UPSCALER_INFO.lock().unwrap_or_else(|e| e.into_inner()) = Some((label, render, output));
}

/// Clears active upscaler metadata when the title switches back to its built-in scaler.
pub(crate) fn clear_upscaler() {
    *UPSCALER_INFO.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub(super) fn adapter_label() -> Option<&'static str> {
    ADAPTER_LABEL.get().map(String::as_str)
}

pub(super) fn upscaler_info() -> Option<(String, [u32; 2], [u32; 2])> {
    UPSCALER_INFO.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Presses of F9 so far (the size is this modulo 3, [`Size::of`]), with the environment's start
/// size; [`UNREAD`] until the environment was read.
static TOGGLES: AtomicU32 = AtomicU32::new(UNREAD);
const UNREAD: u32 = u32::MAX;

/// [`TOGGLES`], read from the environment the first time.
fn toggles() -> u32 {
    let t = TOGGLES.load(Ordering::Acquire);
    if t != UNREAD {
        return t;
    }
    let start = match std::env::var("LARP_PERF_OVERLAY").unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "" | "0" | "off" => Size::Off,
        "mini" | "small" => Size::Small,
        "full" | "2" | "detailed" => Size::Full,
        _ => Size::Medium,
    };
    let _ = TOGGLES.compare_exchange(UNREAD, start as u32, Ordering::AcqRel, Ordering::Acquire);
    TOGGLES.load(Ordering::Acquire)
}

/// The panel's size now.
pub fn size() -> Size {
    Size::of(toggles())
}

/// Whether F9 is held, as last seen.
static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// F9 seen held or not (by the title's input or by [`poll_key`]): a press shows the next size.
pub fn key(held: bool) {
    if HELD.swap(held, Ordering::AcqRel) != held && held {
        toggle();
    }
}

/// F9 read while the game's window has the focus, at most every [`POLL_EVERY_MS`]: the title does not
/// poll its input at every moment (at the start, while it loads), and a press then was lost. (A
/// press is held for longer than that, and the queries are system calls: not made at each present.)
fn poll_key() {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1;
    let last = LAST.load(Ordering::Relaxed);
    if last != 0 && now - last < POLL_EVERY_MS {
        return;
    }
    LAST.store(now, Ordering::Relaxed);
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut pid = 0u32;
    // SAFETY: plain queries of the foreground window and the key's state.
    let ours = unsafe {
        let window = GetForegroundWindow();
        !window.is_invalid() && GetWindowThreadProcessId(window, Some(&mut pid)) != 0 && pid == std::process::id()
    };
    if ours {
        // SAFETY: as above.
        key(unsafe { GetAsyncKeyState(0x78) } as u16 & 0x8000 != 0);
    }
}

/// The time between two readings of F9 by [`poll_key`].
const POLL_EVERY_MS: u64 = 50;

/// The next size: small, medium, full, off, and small again.
pub fn toggle() {
    toggles();
    let now = Size::of(TOGGLES.fetch_add(1, Ordering::AcqRel).wrapping_add(1));
    if now == Size::Off {
        super::hide_corner();
    }
    super::painted::sized(now);
}

/// Shows the panel at `size` from now on (the settings menu): as F9 would after enough presses.
pub fn set_size(size: Size) {
    let t = toggles();
    let ahead = (size as u32 + 4 - t % 4) % 4;
    if ahead == 0 {
        return;
    }
    TOGGLES.store(t + ahead, Ordering::Release);
    if size == Size::Off {
        super::hide_corner();
    }
    super::painted::sized(size);
}

/// Frame generation now: frames shown for each of the title's (0: off), its name, whether it is
/// AMD's (one added to each), and whether Streamline presents the generated frames (our presents
/// then count only the title's).
pub(super) fn generation() -> (u32, &'static str, bool, bool) {
    if crate::slfg::live() {
        let n = crate::slfg::shown_per_frame();
        return if n > 1 { (n, "DLSS", false, true) } else { (0, "", false, true) };
    }
    match crate::dlssfg::running() {
        Some(g) => (
            crate::dlssfg::generated_each() + 1,
            g.name(),
            matches!(g, crate::dlssfg::Generator::Fsr | crate::dlssfg::Generator::Ditto),
            false,
        ),
        None => (0, "", false, false),
    }
}

/// Swap chain presents so far, on either path (the title's frames, and
/// frame generation's own with them).
static PRESENTS: AtomicU64 = AtomicU64::new(0);

/// A swap chain present was made.
pub(crate) fn presented() {
    PRESENTS.fetch_add(1, Ordering::Relaxed);
}

/// The frame line's figures of its last second, as f32 bits (NaN before
/// the first): the card's busy share in percent (NaN too while it is not
/// known), and the megabytes of title memory a frame copied.
static BUSY: AtomicU32 = AtomicU32::new(u32::MAX);
static COPIED: AtomicU32 = AtomicU32::new(u32::MAX);

/// The frame line's figures of the second just counted (`host`'s meter).
pub(crate) fn second(busy_percent: Option<f64>, copied_mb: f64) {
    BUSY.store(
        (busy_percent.unwrap_or(f64::NAN) as f32).to_bits(),
        Ordering::Relaxed,
    );
    COPIED.store((copied_mb as f32).to_bits(), Ordering::Relaxed);
}

pub(super) fn busy_and_copied() -> (f32, f32) {
    (
        f32::from_bits(BUSY.load(Ordering::Relaxed)),
        f32::from_bits(COPIED.load(Ordering::Relaxed)),
    )
}

/// One of the title's frames reached the host's present (on either path).
pub(crate) fn frame() {
    poll_key();
    if Size::of(toggles()) == Size::Off {
        return;
    }
    super::painted::frame(PRESENTS.load(Ordering::Relaxed));
}

/// Frame times (ms) for the 1% low, 0.1% low, and longest frame. Both F9
/// panels use the mean duration of the slowest fraction of title frames.
pub(super) fn frame_lows(times: impl ExactSizeIterator<Item = f32>) -> Option<[f32; 3]> {
    let count = times.len();
    if count < 100 {
        return None;
    }
    let mut samples: Vec<_> = times.collect();
    let one = count.div_ceil(100);
    let tenth = count.div_ceil(1000);
    let descending = |a: &f32, b: &f32| b.total_cmp(a);
    samples.select_nth_unstable_by(one - 1, descending);
    let tail = &mut samples[..one];
    tail.sort_unstable_by(descending);
    Some([tail.iter().sum::<f32>() / one as f32, tail[..tenth].iter().sum::<f32>() / tenth as f32, tail[0]])
}

#[cfg(test)]
#[test]
fn frame_lows_match_the_sorted_tail_across_cutoffs_and_ties() {
    for n in [0usize, 99, 100, 101, 200, 999, 1000, 1001, 3600] {
        let mut times: Vec<_> = (0..n).map(|i| (i * 37 % 53 + 5) as f32).collect();
        let got = frame_lows(times.iter().copied());
        if n < 100 {
            assert_eq!(got, None);
            continue;
        }
        times.sort_by(|a, b| b.total_cmp(a));
        let mean = |k: usize| times[..k].iter().sum::<f32>() / k as f32;
        assert_eq!(got, Some([mean(n.div_ceil(100)), mean(n.div_ceil(1000)), times[0]]));
    }
}

#[cfg(test)]
#[test]
fn size_cycles_through_off_small_medium_and_full() {
    assert_eq!(Size::of(0), Size::Off);
    assert_eq!(Size::of(1), Size::Small);
    assert_eq!(Size::of(2), Size::Medium);
    assert_eq!(Size::of(3), Size::Full);
    assert_eq!(Size::of(4), Size::Off);
}

