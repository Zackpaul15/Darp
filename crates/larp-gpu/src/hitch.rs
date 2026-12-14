//! Where every thread is when a frame runs long in the world (T3-PERF-003).
//!
//! `LARP_HITCH_STACKS_MS=<ms>` (off when unset, empty, `0` or not a number;
//! values under [`MIN_MS`] are raised to it): a thread of ours looks at the
//! frame count every [`TICK_MS`]. When the title's frame has run that long
//! while the last second counted as the world (`crate::sessionwatch`), it
//! writes every thread's stack (`larp_loader::write_stacks`, `module+rva`
//! with priorities) and the waits our threads noted (`crate::stall`) to
//! `hitches.log` in `LARP_DATA_DIR`. If the frame is still running
//! [`SECOND_MS`] later it writes them again: a thread at the same place both
//! times is blocked there, one that moved is busy. When the frame ends it
//! writes how long the frame ran. At most [`MAX_FRAMES`] frames a run are
//! written, and one line in the log says each.
//!
//! The times are as this thread sees them: a frame's start and end are each
//! noticed up to [`TICK_MS`] late, so a length is off by up to that either
//! way, and one that ends during a snapshot is counted to the snapshot's
//! end. Taking the stacks suspends each thread in turn while its stack is
//! copied, so a snapshot lengthens the frame it looks at ("snapshot took"
//! says by how much); this thread runs at time-critical priority so that a
//! suspended thread is never left waiting on it. An alt-tab or a load begun
//! from the world can count as a long frame. Nothing runs while the switch
//! is off.

use std::io::Write;
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How often the frame count is looked at.
const TICK_MS: u64 = 25;
/// The least threshold: under it most frames in a heavy scene would count.
const MIN_MS: u64 = 50;
/// After the first snapshot of a frame, how long until the second.
const SECOND_MS: u64 = 250;
/// Frames written in one run, at most.
const MAX_FRAMES: u32 = 40;

/// Which snapshot of a frame is due.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Shot {
    First,
    Second,
}

/// `LARP_HITCH_STACKS_MS` as a threshold in ms: 0 (off) when unset, empty,
/// `0` or not a whole number; otherwise at least [`MIN_MS`].
fn parse_ms(value: Option<&str>) -> u64 {
    match value.and_then(|v| v.trim().parse::<u64>().ok()) {
        None | Some(0) => 0,
        Some(ms) => ms.max(MIN_MS),
    }
}

fn after_ms() -> u64 {
    static MS: OnceLock<u64> = OnceLock::new();
    *MS.get_or_init(|| parse_ms(std::env::var("LARP_HITCH_STACKS_MS").ok().as_deref()))
}

/// The snapshot due for a frame that has run `elapsed` ms, of which `taken`
/// were already written: the first once it passes `after` (while frames are
/// `left` to write and the last second was the world), the second
/// [`SECOND_MS`] after that.
fn due(elapsed: u64, taken: u8, after: u64, left: bool, world: bool) -> Option<Shot> {
    match taken {
        0 if left && world && elapsed >= after => Some(Shot::First),
        1 if elapsed >= after + SECOND_MS => Some(Shot::Second),
        _ => None,
    }
}

/// What hands every thread's stack to a line writer
/// (`larp_loader::write_stacks`, [`stacks_with`]).
static STACKS: OnceLock<fn(&mut dyn FnMut(&str))> = OnceLock::new();

/// Keeps `write` for the snapshots.
pub(crate) fn stacks_with(write: fn(&mut dyn FnMut(&str))) {
    let _ = STACKS.set(write);
}

/// Starts the watching thread, once, if the switch is on.
pub(crate) fn start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let after = after_ms();
    if after == 0 {
        return;
    }
    ONCE.call_once(|| {
        let Some(dir) = larp_core::config::env_path("LARP_DATA_DIR") else {
            tracing::warn!("hitch stacks: LARP_DATA_DIR is not set, so there is nowhere to write; off");
            return;
        };
        let path = std::path::Path::new(&dir).join("hitches.log");
        tracing::info!(
            after_ms = after,
            path = %path.display(),
            "hitch stacks: every thread's stack is written when a frame in the world runs this long, and again \
             {SECOND_MS} ms later (at most {MAX_FRAMES} frames)"
        );
        let _ = std::thread::Builder::new()
            .name("larp-hitch".into())
            .spawn(move || watch(after, &path));
    });
}

fn unix_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

fn append(path: &std::path::Path, text: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(text.as_bytes());
    }
}

fn watch(after: u64, path: &std::path::Path) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
    // SAFETY: sets this thread's own priority. It sleeps nearly all the time.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    let mut frame = crate::frame::current();
    let mut since = Instant::now();
    let mut taken = 0u8;
    let mut written = 0u32;
    loop {
        std::thread::sleep(Duration::from_millis(TICK_MS));
        let now = crate::frame::current();
        if now != frame {
            if taken > 0 {
                append(
                    path,
                    &format!(
                        "hitch {written}: frame {frame} ran {} ms (ended at unix ms {})\n\n",
                        since.elapsed().as_millis(),
                        unix_ms()
                    ),
                );
            }
            (frame, since, taken) = (now, Instant::now(), 0);
            continue;
        }
        let elapsed = since.elapsed().as_millis() as u64;
        let Some(shot) = due(elapsed, taken, after, written < MAX_FRAMES, crate::sessionwatch::in_world()) else {
            continue;
        };
        taken += 1;
        if shot == Shot::First {
            written += 1;
        }
        let began = Instant::now();
        let mut text = format!(
            "hitch {written} snapshot {taken}: frame {frame} running {elapsed} ms (unix ms {})\n",
            unix_ms()
        );
        if let Some(write) = STACKS.get() {
            write(&mut |line| {
                text.push_str(line);
                text.push('\n');
            });
        }
        let (head, lines) = crate::stall::report(&format!("hitch {written} snapshot {taken}"));
        text.push_str(&head);
        text.push('\n');
        for line in &lines {
            text.push_str("  ");
            text.push_str(line);
            text.push('\n');
        }
        let took = began.elapsed().as_millis();
        text.push_str(&format!("snapshot took {took} ms\n"));
        append(path, &text);
        if shot == Shot::First {
            tracing::info!(
                hitch = written,
                frame,
                running_ms = elapsed,
                snapshot_ms = took,
                "hitch stacks: a frame in the world ran long; every thread's stack is in hitches.log"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MIN_MS, SECOND_MS, Shot, due, parse_ms};

    #[test]
    fn the_switch_is_off_unless_a_number_and_raised_to_the_least() {
        assert_eq!(parse_ms(None), 0);
        assert_eq!(parse_ms(Some("")), 0);
        assert_eq!(parse_ms(Some("0")), 0);
        assert_eq!(parse_ms(Some(" 0 ")), 0);
        assert_eq!(parse_ms(Some("soon")), 0);
        assert_eq!(parse_ms(Some("-150")), 0);
        assert_eq!(parse_ms(Some("150")), 150);
        assert_eq!(parse_ms(Some(" 150 ")), 150);
        assert_eq!(parse_ms(Some("10")), MIN_MS);
    }

    #[test]
    fn the_first_snapshot_waits_for_the_threshold_in_the_world_with_frames_left() {
        assert_eq!(due(149, 0, 150, true, true), None);
        assert_eq!(due(150, 0, 150, true, true), Some(Shot::First));
        assert_eq!(due(900, 0, 150, true, true), Some(Shot::First));
        assert_eq!(due(900, 0, 150, true, false), None, "a load or a menu is not written");
        assert_eq!(due(900, 0, 150, false, true), None, "no frames left to write");
    }

    #[test]
    fn the_second_snapshot_comes_later_in_the_same_frame_and_then_no_more() {
        assert_eq!(due(150 + SECOND_MS - 1, 1, 150, true, true), None);
        assert_eq!(due(150 + SECOND_MS, 1, 150, true, true), Some(Shot::Second));
        // Once a frame is being written it is finished, out of the world or
        // with no frames left.
        assert_eq!(due(150 + SECOND_MS, 1, 150, false, false), Some(Shot::Second));
        assert_eq!(due(10_000, 2, 150, true, true), None);
    }
}
