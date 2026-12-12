//! A mark in the log at a key press, with a picture: for the moment the
//! player sees something wrong and cannot say where or when afterwards.
//!
//! F11, read while the game's window has the focus ([`frame`], at most
//! every [`POLL_EVERY_MS`]). A press writes one line to the log (the
//! mark's number, the frame, where the title's camera stood and looked,
//! what upscales and what generates frames, and the picture's file) and
//! saves the frame two presents on as a PNG at full size, taken before the
//! layer's own panels are drawn over it. A small panel at the top says the
//! mark was taken.
//!
//! The pictures go to `logs\marks` beside the play logs: the `logs` folder
//! beside the executable's own folder (a release package, `bin\darp-core.exe`
//! and `logs`), else the one a folder further up (a build under
//! `runtime\builds\<name>`, `runtime\logs`); the mark's line names its file. No switch moves them (the fork adds no
//! environment switches). They hold the title's picture: never in Git.
//!
//! The camera is the last one read where the title's upscaler dispatch was
//! answered ([`camera_seen`], from `crate::dlssfg`): a thread of the
//! title's reads it, the thread that presents cannot. With the title's own
//! upscaler nothing answers the dispatch and the mark says so.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::{D3D12_PLACED_SUBRESOURCE_FOOTPRINT, ID3D12Resource};

/// F11.
const KEY: i32 = 0x7A;

/// The time between two readings of the key.
const POLL_EVERY_MS: u64 = 50;

/// How long the panel that says a mark was taken stays.
const SHOWN_MS: u64 = 2000;

/// A camera older than this is not the mark's (the title stopped
/// dispatching its upscaler: a menu, a loading screen, its own upscaler).
const CAMERA_FRESH_MS: u64 = 1000;

/// Marks taken so far.
static COUNT: AtomicU32 = AtomicU32::new(0);

/// The frame whose picture is the last mark's, `u64::MAX` for none.
static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);

/// Whether the key is held, as last seen.
static HELD: AtomicBool = AtomicBool::new(false);

/// When the panel goes ([`now_ms`]), 0 for no panel of ours.
static HIDE_AT: AtomicU64 = AtomicU64::new(0);

/// The file the picture of [`FRAME`] goes to.
static PICTURE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The title's camera as last read, and when ([`now_ms`]).
static CAMERA: Mutex<Option<([[f32; 4]; 4], u64)>> = Mutex::new(None);

/// Milliseconds since the first call, from 1.
fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
}

/// The title's camera of the frame being recorded (`crate::dlssfg`, where
/// the upscaler's dispatch is answered, on the title's thread).
pub(crate) fn camera_seen(camera: Option<&crate::dlssfg::Camera>) {
    if let Some(camera) = camera {
        *CAMERA.lock().unwrap_or_else(|e| e.into_inner()) = Some((camera.matrix, now_ms()));
    }
}

/// Where a camera matrix stands and looks: its position in the world (row
/// 3) and its forward axis (row 2 is back).
fn place(matrix: &[[f32; 4]; 4]) -> ([f32; 3], [f32; 3]) {
    let row = |i: usize, sign: f32| [0, 1, 2].map(|j| matrix[i][j] * sign);
    (row(3, 1.0), row(2, -1.0))
}

/// The camera part of a mark's line: `seen` is the last camera and its
/// time, `now` the mark's.
fn camera_text(seen: Option<([[f32; 4]; 4], u64)>, now: u64) -> String {
    match seen {
        Some((matrix, at)) if now.saturating_sub(at) <= CAMERA_FRESH_MS => {
            let (at, to) = place(&matrix);
            format!("at ({:.1}, {:.1}, {:.1}) looking ({:.2}, {:.2}, {:.2})", at[0], at[1], at[2], to[0], to[1], to[2])
        }
        Some(_) => "not known (none read in the last second)".to_owned(),
        None => "not known (none read this run)".to_owned(),
    }
}

/// The folder the pictures go to: `marks` in the play logs' folder. That is the
/// `logs` beside `exe`'s own folder when it is there (`is_dir`; a release package
/// holds `bin\darp-core.exe` and `logs` side by side), else the `logs` a folder
/// further up when that one is there (a build under `runtime\builds\<name>`),
/// else the first: never a folder above the package's own.
fn folder_of(exe: Option<&Path>, is_dir: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let root = exe?.parent()?.parent()?;
    let near = root.join("logs");
    let far = root.parent().map(|up| up.join("logs")).filter(|far| !is_dir(&near) && is_dir(far));
    Some(far.unwrap_or(near).join("marks"))
}

fn folder() -> Option<&'static PathBuf> {
    static FOLDER: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    FOLDER.get_or_init(|| folder_of(std::env::current_exe().ok().as_deref(), Path::is_dir)).as_ref()
}

/// A picture's file name: the time in seconds since 1970 and the mark's
/// number in the run, so that runs do not overwrite each other's.
fn file_name(unix_seconds: u64, n: u32) -> String {
    format!("mark-{unix_seconds}-{n:03}.png")
}

/// Whether `held` after `before` is a press.
fn pressed(before: bool, held: bool) -> bool {
    held && !before
}

/// One of the title's frames reached the host's present: the key is read,
/// and the panel of a mark taken [`SHOWN_MS`] ago goes.
pub(crate) fn frame() {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = now_ms();
    let last = LAST.load(Relaxed);
    if last != 0 && now - last < POLL_EVERY_MS {
        return;
    }
    LAST.store(now, Relaxed);
    let hide_at = HIDE_AT.load(Relaxed);
    if hide_at != 0 && now >= hide_at && HIDE_AT.compare_exchange(hide_at, 0, Relaxed, Relaxed).is_ok() {
        crate::overlay::hide_top();
    }
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut pid = 0u32;
    // SAFETY: plain queries of the foreground window and the key's state.
    let held = unsafe {
        let window = GetForegroundWindow();
        !window.is_invalid()
            && GetWindowThreadProcessId(window, Some(&mut pid)) != 0
            && pid == std::process::id()
            && GetAsyncKeyState(KEY) as u16 & 0x8000 != 0
    };
    if pressed(HELD.swap(held, Relaxed), held) {
        mark(now);
    }
}

/// Takes a mark: its line in the log, its picture asked for, its panel.
fn mark(now: u64) {
    let n = COUNT.fetch_add(1, Relaxed) + 1;
    // Two presents on: the next may already be past the point where its
    // picture is read back.
    let frame = crate::queue::presented() + 2;
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let picture = folder().and_then(|folder| match std::fs::create_dir_all(folder) {
        Ok(()) => Some(folder.join(file_name(unix, n))),
        Err(e) => {
            tracing::warn!(error = %e, folder = %folder.display(), "mark: no folder for the picture");
            None
        }
    });
    let camera = camera_text(*CAMERA.lock().unwrap_or_else(|e| e.into_inner()), now);
    tracing::info!(
        mark = n,
        frame,
        camera = %camera,
        upscaler = %named(crate::dlss::status(), "off (the title's own)"),
        generation = %named(crate::dlssfg::status(), "off"),
        picture = %picture.as_ref().map_or_else(|| "none".to_owned(), |p| p.display().to_string()),
        "MARK: the player marked this moment (F11)"
    );
    if picture.is_some() {
        *PICTURE.lock().unwrap_or_else(|e| e.into_inner()) = picture;
        FRAME.store(frame, Relaxed);
    }
    crate::overlay::show_at_top(panel(n));
    HIDE_AT.store(now + SHOWN_MS, Relaxed);
}

/// The panel that says mark `n` was taken.
fn panel(n: u32) -> crate::overlay::Panel {
    use crate::overlay::{Band, Panel, Row, Span, Tone};
    const COLUMNS: u16 = 12;
    Panel {
        columns: COLUMNS,
        rows: vec![Row { band: Band::Plain, spans: vec![Span { column: 0, text: format!("MARK {n}"), tone: Tone::Value }] }],
    }
    .fit(COLUMNS)
}

/// Whether frame `n`'s picture is a mark's: it is then read back at its
/// present ([`save`]).
pub(crate) fn wanted(n: u64) -> bool {
    FRAME.load(Relaxed) == n
}

/// Saves frame `n`, read back at its present, as its mark's picture.
pub(crate) fn save(n: u64, buffer: &ID3D12Resource, footprint: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT) {
    if FRAME.compare_exchange(n, u64::MAX, Relaxed, Relaxed).is_err() {
        return;
    }
    let Some(path) = PICTURE.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    if !crate::capture::save_read_back_as(path.clone(), 1, buffer, footprint) {
        tracing::warn!(path = %path.display(), "mark: the picture was not saved");
    }
}

/// A status as the mark line gives it: the layer's own says nothing when
/// its upscaler or frame generation is off, and a mark must name that.
fn named(status: String, off: &str) -> String {
    if status.trim().is_empty() { off.to_owned() } else { status }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_that_says_nothing_is_named_as_off() {
        assert_eq!(named(String::new(), "off"), "off");
        assert_eq!(named("  ".to_owned(), "off"), "off");
        assert_eq!(named("FSR 4.1.2 answers.".to_owned(), "off"), "FSR 4.1.2 answers.");
    }

    #[test]
    fn a_camera_matrix_gives_its_position_and_its_forward_axis() {
        let matrix = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [120.5, -340.25, 18.0, 1.0]];
        let (at, to) = place(&matrix);
        assert_eq!(at, [120.5, -340.25, 18.0]);
        // Row 2 is back: forward is its negative.
        assert_eq!(to, [0.0, 1.0, 0.0]);
    }

    #[test]
    fn a_fresh_camera_is_written_and_a_stale_or_missing_one_is_said_to_be() {
        let matrix = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [1.0, 2.0, 3.0, 1.0]];
        assert_eq!(camera_text(Some((matrix, 5000)), 5400), "at (1.0, 2.0, 3.0) looking (-0.00, -0.00, -1.00)");
        assert_eq!(camera_text(Some((matrix, 5000)), 5000 + CAMERA_FRESH_MS + 1), "not known (none read in the last second)");
        assert_eq!(camera_text(None, 5000), "not known (none read this run)");
    }

    #[test]
    fn the_folder_is_marks_in_the_play_logs_folder() {
        let there = |dirs: &'static [&'static str]| move |p: &Path| dirs.iter().any(|d| Path::new(d) == p);

        // A build under `runtime\builds\<name>`: the logs are a folder further up.
        let exe = Path::new(r"F:\port\runtime\builds\v1\larp.exe");
        assert_eq!(
            folder_of(Some(exe), there(&[r"F:\port\runtime\logs"])),
            Some(PathBuf::from(r"F:\port\runtime\logs\marks"))
        );

        // A release package: `logs` is beside `bin`, and nothing above the package is used,
        // also when a `logs` folder happens to be there.
        let exe = Path::new(r"C:\Darp\bin\darp-core.exe");
        assert_eq!(folder_of(Some(exe), there(&[r"C:\Darp\logs"])), Some(PathBuf::from(r"C:\Darp\logs\marks")));
        assert_eq!(
            folder_of(Some(exe), there(&[r"C:\Darp\logs", r"C:\logs"])),
            Some(PathBuf::from(r"C:\Darp\logs\marks"))
        );

        // Neither folder there yet: the package's own.
        assert_eq!(folder_of(Some(exe), there(&[])), Some(PathBuf::from(r"C:\Darp\logs\marks")));

        assert_eq!(folder_of(None, there(&[])), None);
        assert_eq!(folder_of(Some(Path::new("larp.exe")), there(&[])), None);
    }

    #[test]
    fn a_picture_is_named_by_the_time_and_the_marks_number() {
        assert_eq!(file_name(1_797_000_000, 7), "mark-1797000000-007.png");
    }

    #[test]
    fn only_the_change_from_released_to_held_is_a_press() {
        assert!(pressed(false, true));
        assert!(!pressed(true, true));
        assert!(!pressed(true, false));
        assert!(!pressed(false, false));
    }

    #[test]
    fn the_panel_names_the_mark() {
        let p = panel(3);
        assert_eq!(p.rows[0].spans[0].text, "MARK 3");
    }
}
