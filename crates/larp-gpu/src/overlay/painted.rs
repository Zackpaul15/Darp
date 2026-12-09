//! The Royal Purple dark-glass performance HUD (`Small` / `Medium` / `Full`), painted on a
//! dedicated background thread (`larp-perf-panel`) so the game's present thread only records
//! frame timestamps and sends lightweight snapshots.

mod canvas;
mod cards;
mod paint;
mod small;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::hostmem::{Place, Pool};
use paint::{PoolEntry, Snapshot, VramSnapshot};

/// How often the panel is painted anew (250 ms for Medium/Full bar graphs, 500 ms for Mini).
const EVERY_MINI: Duration = Duration::from_millis(500);
const EVERY_CARDS: Duration = Duration::from_millis(250);
/// What the 1 % / 0.1 % lows are computed over.
const MINUTE_MS: f64 = 60_000.0;
/// Maximum recent frame times kept for the bar graph.
const MAX_GRAPH_BARS: usize = 120;
/// After the panel opens, frames are not counted toward lows for this long.
const WARM_MS: f64 = 2000.0;
/// The shortest while a rate is figured over.
const MIN_RATE_MS: f64 = 100.0;
/// A pool with less than this on the card is grouped into "the smaller ones".
const ROW_LEAST: u64 = 64 << 20;

/// The output's size the panel was last asked for, as `width << 32 | height` (0: not yet).
static OUTPUT: AtomicU64 = AtomicU64::new(0);

/// The frames recorded while the panel shows.
struct Recorder {
    start: Instant,
    /// The last minute's counted frames: when each ended (ms since `start`) and its time.
    minute: VecDeque<(f64, f32)>,
    /// Recent frame times (ms) for the live bar graph, oldest first.
    bars: VecDeque<f32>,
    /// The presents' count and the time at the last paint, and the title's frames since.
    counts: (u64, f64, u32),
    last_paint: f64,
    last_size: super::perf::Size,
    /// When the last frame was noted.
    last_frame: Option<Instant>,
    to_paint: Sender<Snapshot>,
}

static RECORDER: Mutex<Option<Recorder>> = Mutex::new(None);

/// One of the title's frames reached the host's present while any F9 HUD size is active.
pub(super) fn frame(presents: u64) {
    let mut held = RECORDER.lock().unwrap_or_else(|e| e.into_inner());
    let size = super::perf::size();
    if size == super::perf::Size::Off {
        return;
    }
    let r = held.get_or_insert_with(|| Recorder {
        start: Instant::now(),
        minute: VecDeque::new(),
        bars: VecDeque::with_capacity(MAX_GRAPH_BARS + 1),
        counts: (presents, 0.0, 0),
        last_paint: -1e9,
        last_size: size,
        last_frame: None,
        to_paint: painter(),
    });
    let at = Instant::now();
    let now = at.duration_since(r.start).as_secs_f64() * 1000.0;
    let ms = r
        .last_frame
        .replace(at)
        .map_or(0.0, |last| at.duration_since(last).as_secs_f32() * 1000.0);
    r.counts.2 += 1;
    if ms > 0.0 {
        r.bars.push_back(ms);
        while r.bars.len() > MAX_GRAPH_BARS {
            r.bars.pop_front();
        }
        if now >= WARM_MS {
            r.minute.push_back((now, ms));
            while r.minute.front().is_some_and(|f| now - f.0 > MINUTE_MS) {
                r.minute.pop_front();
            }
        }
    }
    let size_changed = r.last_size != size;
    if size_changed {
        r.last_size = size;
    }
    let every = match size {
        super::perf::Size::Small => EVERY_MINI,
        _ => EVERY_CARDS,
    };
    if !size_changed
        && (now - r.last_paint < every.as_secs_f64() * 1000.0 || now - r.counts.1 < MIN_RATE_MS)
    {
        return;
    }
    r.last_paint = now;
    let snapshot = r.snapshot(now, presents, size);
    let _ = r.to_paint.send(snapshot);
}

/// F9 or the settings menu changed the panel's size to `size`.
pub(super) fn sized(size: super::perf::Size) {
    let mut held = RECORDER.lock().unwrap_or_else(|e| e.into_inner());
    if size == super::perf::Size::Off {
        *held = None;
        super::hide_corner();
    } else if let Some(r) = held.as_mut() {
        // Keep the 60s frame history & bar graph intact across Mini -> Medium -> Full,
        // and force an immediate repaint on the very next frame.
        r.last_paint = -1e9;
    }
}

fn pool_color(pool: Pool) -> [u8; 3] {
    match pool {
        Pool::Streamed => [86, 156, 255],
        Pool::Textures => [255, 146, 72],
        Pool::Copies => [96, 206, 124],
        Pool::FedHeap => [236, 206, 76],
        Pool::Geometry => [184, 124, 255],
        Pool::RayTracing => [255, 98, 124],
        Pool::Bind => [80, 214, 214],
        Pool::FrameGen => [244, 124, 206],
        Pool::Sharpen => [140, 232, 176],
        Pool::Upload => [168, 196, 92],
        Pool::ReadBack => [204, 164, 126],
        Pool::Diagnostics => [164, 164, 196],
        Pool::AliasPool => [226, 232, 120],
    }
}

const FREE_COLOR: [u8; 3] = [112, 132, 162];
const OTHER_COLOR: [u8; 3] = [136, 140, 150];
const UNNAMED_COLOR: [u8; 3] = [84, 92, 110];

fn capture_vram() -> VramSnapshot {
    let Some(g) = crate::host::host().and_then(|h| h.video_memory_groups()) else {
        return VramSnapshot::default();
    };
    let budget = g[0][0];
    let used = g[0][1];
    let target = crate::cardmem::figures().map_or(budget, |f| f.target());
    let a = crate::hostmem::now();
    let mut parts: Vec<(String, u64, [u8; 3], bool)> = a
        .largest(Place::Card)
        .into_iter()
        .map(|(p, bytes)| (p.name().to_owned(), bytes, pool_color(p), false))
        .collect();
    if a.free[Place::Card as usize] > 0 {
        parts.push((
            larp_core::i18n::text("perf.heaps_free").to_owned(),
            a.free[Place::Card as usize],
            FREE_COLOR,
            false,
        ));
    }
    parts.sort_by_key(|p| std::cmp::Reverse(p.1));
    let named = a.total(Place::Card);
    let unnamed = used.saturating_sub(named);
    let bar_scale = budget.max(used).max(named).max(1);
    let mut bar_segments: Vec<(u64, [u8; 3])> = parts.iter().map(|p| (p.1, p.2)).collect();
    if unnamed > 0 {
        bar_segments.push((unnamed, UNNAMED_COLOR));
        let at = parts.iter().position(|p| p.1 < unnamed).unwrap_or(parts.len());
        parts.insert(
            at,
            (
                larp_core::i18n::text("perf.unnamed_vram").to_owned(),
                unnamed,
                UNNAMED_COLOR,
                true,
            ),
        );
    }
    let small_sum: u64 = parts.iter().filter(|p| p.1 < ROW_LEAST).map(|p| p.1).sum();
    parts.retain(|p| p.1 >= ROW_LEAST);
    if small_sum > 0 {
        parts.push((
            larp_core::i18n::text("perf.smaller_pools").to_owned(),
            small_sum,
            OTHER_COLOR,
            false,
        ));
    }
    let rows = parts
        .into_iter()
        .map(|(name, bytes, color, dim_name)| PoolEntry {
            name,
            bytes,
            color,
            dim_name,
        })
        .collect();
    VramSnapshot {
        available: true,
        used,
        target,
        budget,
        shared_used: g[1][1],
        shared_budget: g[1][0],
        bar_scale,
        bar_segments,
        rows,
    }
}

impl Recorder {
    fn snapshot(&mut self, now: f64, presents: u64, size: super::perf::Size) -> Snapshot {
        let (presents0, at0, frames) = self.counts;
        let secs = ((now - at0) / 1000.0).max(0.001);
        let title = f64::from(frames) / secs;
        let screen = (presents - presents0) as f64 / secs;
        self.counts = (presents, now, 0);
        let lows = super::perf::frame_lows(self.minute.iter().map(|f| f.1));
        let (times, fg_name, amd, streamline) = super::perf::generation();
        let (_, height) = output();

        let (low1_fps, low1_ms, low01_ms, longest_ms) = match lows {
            Some([one, tenth, longest]) => (1000.0 / f64::from(one), one, tenth, longest),
            None => (0.0, 0.0, 0.0, 0.0),
        };

        let is_cards = matches!(size, super::perf::Size::Medium | super::perf::Size::Full);
        let is_full = size == super::perf::Size::Full;

        let (gpu_busy, gpu_copied_mb) = if is_cards {
            super::perf::busy_and_copied()
        } else {
            (f32::NAN, f32::NAN)
        };
        let (ram_ws, ram_commit) = if is_cards {
            crate::host::working_set_and_commit()
        } else {
            (0, 0)
        };
        let phys_ram = if is_full {
            crate::host::physical_ram()
        } else {
            None
        };
        let host_pools = if is_full {
            crate::hostmem::now().total(Place::Pc)
        } else {
            0
        };
        let vram = if is_cards {
            capture_vram()
        } else {
            VramSnapshot::default()
        };
        let [made, loaded, making, waiting] = if is_cards {
            crate::pipeline::host_counts()
        } else {
            [0; 4]
        };

        let (cpu, gpu, session, upscaler, profile) = if is_full {
            let console_name = match crate::console::current() {
                crate::console::Console::SeriesX => "Series X",
                crate::console::Console::SeriesS => "Series S",
            };
            let interval = crate::frame::current();
            let profile = if interval > 0 {
                let cap = (10_000_000u64 + interval / 2) / interval;
                format!("{console_name}  {cap} fps cap")
            } else {
                console_name.to_owned()
            };
            (
                super::perf::cpu_label().to_owned(),
                super::perf::adapter_label().unwrap_or("GPU").to_owned(),
                super::perf::session_elapsed(),
                super::perf::upscaler_info(),
                profile,
            )
        } else {
            (String::new(), String::new(), String::new(), None, String::new())
        };

        Snapshot {
            size,
            fps: title,
            frame_ms: if title > 0.0 { 1000.0 / title } else { 0.0 },
            low1_fps,
            low1_ms,
            low01_ms,
            longest_ms,
            generation: (times, amd),
            fg_name,
            screen_fps: if times > 1 && streamline {
                title * f64::from(times)
            } else if times > 1 {
                screen
            } else {
                title
            },
            counted: lows.is_some(),
            height,
            bars_ms: if is_cards {
                self.bars.iter().copied().collect()
            } else {
                Vec::new()
            },
            gpu_busy,
            gpu_copied_mb,
            ram_ws,
            ram_commit,
            phys_ram,
            host_pools,
            vram,
            pipelines_total: made + loaded,
            pipelines_making: making,
            pipelines_waiting: waiting,
            cpu,
            gpu,
            session,
            upscaler,
            profile,
        }
    }
}

fn output() -> (u32, u32) {
    match OUTPUT.load(Ordering::Relaxed) {
        0 => (1920, 1080),
        v => ((v >> 32) as u32, v as u32),
    }
}

/// A painted picture: its size and straight-alpha pixels.
type Strip = Arc<(u32, u32, Vec<[u8; 4]>)>;

/// Starts the painting thread; it ends when the recorder (the sender) goes.
fn painter() -> Sender<Snapshot> {
    let (to, from) = std::sync::mpsc::channel::<Snapshot>();
    let _ = std::thread::Builder::new()
        .name("larp-perf-panel".into())
        .spawn(move || paint_loop(from));
    to
}

fn paint_loop(from: Receiver<Snapshot>) {
    while let Ok(mut s) = from.recv() {
        // Only the newest.
        while let Ok(newer) = from.try_recv() {
            s = newer;
        }
        if RECORDER.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
            continue;
        }
        let canvas = match s.size {
            super::perf::Size::Small => small::paint(&s, s.height),
            super::perf::Size::Medium => cards::paint(&s, false),
            super::perf::Size::Full => cards::paint(&s, true),
            super::perf::Size::Off => continue,
        };
        let strip = Arc::new((canvas.w, canvas.h, straight(&canvas.px)));
        let held = RECORDER.lock().unwrap_or_else(|e| e.into_inner());
        if held.is_some() && super::perf::size() == s.size {
            super::show_painted_in_corner(shows(strip));
        }
    }
}

/// Premultiplied RGBA bytes as straight-alpha pixels.
fn straight(px: &[u8]) -> Vec<[u8; 4]> {
    px.chunks_exact(4)
        .map(|p| {
            let a = p[3];
            if a == 0 {
                [0, 0, 0, 0]
            } else {
                let un =
                    |c: u8| ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
                [un(p[0]), un(p[1]), un(p[2]), a]
            }
        })
        .collect()
}

/// A painter for the overlay giving `strip`, if it was painted for that output.
fn shows(strip: Strip) -> super::Painter {
    let painted_for = output();
    Arc::new(move |w, h| {
        OUTPUT.store((u64::from(w) << 32) | u64::from(h), Ordering::Relaxed);
        ((w, h) == painted_for && strip.1 > 0).then(|| (strip.0, strip.1, strip.2.clone()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recorder with `frames` counted frames in its last minute, as 10 ms ones.
    fn recorder_with(frames: usize) -> Recorder {
        let (to_paint, _) = std::sync::mpsc::channel();
        Recorder {
            start: Instant::now(),
            minute: (0..frames).map(|i| (i as f64, 10.0)).collect(),
            bars: VecDeque::new(),
            counts: (0, 0.0, 0),
            last_paint: -1e9,
            last_size: super::super::perf::Size::Small,
            last_frame: None,
            to_paint,
        }
    }

    /// The 1 % low is shown from 100 frames and includes the whole slow tail.
    #[test]
    fn low_needs_enough_frames() {
        assert!(!recorder_with(0).snapshot(1000.0, 0, super::super::perf::Size::Small).counted);
        assert!(!recorder_with(1).snapshot(1000.0, 0, super::super::perf::Size::Small).counted);
        assert!(!recorder_with(99).snapshot(1000.0, 0, super::super::perf::Size::Small).counted);
        assert!(recorder_with(100).snapshot(1000.0, 0, super::super::perf::Size::Small).counted);
        let mut r = recorder_with(200);
        r.minute[0].1 = 90.0;
        assert_eq!(r.snapshot(2000.0, 0, super::super::perf::Size::Small).low1_fps, 20.0);
    }

    /// Smoke-tests that Small, Medium, and Full Royal Purple dark-glass cards render non-empty
    /// RGBA strips without panicking.
    #[test]
    fn royal_purple_cards_render_all_sizes() {
        let s = Snapshot {
            size: super::super::perf::Size::Full,
            fps: 30.0,
            frame_ms: 33.3,
            low1_fps: 29.0,
            low1_ms: 34.5,
            low01_ms: 38.2,
            longest_ms: 42.1,
            generation: (2, true),
            fg_name: "FSR",
            screen_fps: 60.0,
            counted: true,
            height: 1440,
            bars_ms: vec![33.3; 60],
            gpu_busy: 92.0,
            gpu_copied_mb: 14.0,
            ram_ws: 10 << 30,
            ram_commit: 22 << 30,
            phys_ram: Some((24 << 30, 48 << 30)),
            host_pools: 2 << 30,
            vram: VramSnapshot {
                available: true,
                used: 10 << 30,
                target: 12 << 30,
                budget: 15 << 30,
                shared_used: 1 << 30,
                shared_budget: 24 << 30,
                bar_scale: 15 << 30,
                bar_segments: vec![(4 << 30, [255, 146, 72]), (3 << 30, [86, 156, 255])],
                rows: vec![
                    PoolEntry {
                        name: "texture objects".into(),
                        bytes: 4 << 30,
                        color: [255, 146, 72],
                        dim_name: false,
                    },
                    PoolEntry {
                        name: "streamed textures".into(),
                        bytes: 3 << 30,
                        color: [86, 156, 255],
                        dim_name: false,
                    },
                ],
            },
            pipelines_total: 88_767,
            pipelines_making: 0,
            pipelines_waiting: 0,
            cpu: "Ryzen 7 7800X3D".into(),
            gpu: "RX 9070 XT [RDNA 4]".into(),
            session: "00:12:34".into(),
            upscaler: Some(("FSR 4.1.2".into(), [1712, 960], [2560, 1440])),
            profile: "Series X  30 fps cap".into(),
        };

        let c_small = small::paint(&s, 1440);
        let c_med = cards::paint(&s, false);
        let c_full = cards::paint(&s, true);
        assert!(c_small.w > 0 && c_small.h > 0);
        assert!(c_med.w > 0 && c_med.h > c_small.h);
        assert!(c_full.w == c_med.w && c_full.h > c_med.h);
        assert!(c_full.px.iter().any(|&b| b > 0));
    }
}
