//! The launcher window drawn with Direct2D and DirectWrite.
//!
//! [`Model`] is everything the pages show. [`pages::layout_page`] turns it into
//! positioned [`widgets::Widget`]s for the window's size and DPI (pure, tested);
//! [`d2d`] draws them, over the background picture ([`picture`]), or the
//! purple gradient of [`background`] when the picture cannot be decoded. DARP
//! and PLAY are drawn letters ([`logo`]). The keyboard, the mouse and the
//! controller ([`gamepad`]) share one focus model ([`focus`]).

pub mod backdrop;
pub mod background;
pub mod content;
pub mod d2d;
pub mod focus;
pub mod gamepad;
pub mod gfx_window;
pub mod logo;
pub mod pages;
pub mod picture;
pub mod text;
pub mod theme;
pub mod widgets;

use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmSetWindowAttribute,
};

use crate::logic::{CacheStatus, GpuInfo, UpscalerStatus};
use crate::session::{self, Exit, Summary};
use widgets::ButtonId;

/// The native title bar in the launcher's palette: dark mode, the caption
/// colour, the border and the text (both windows).
pub fn dress_title_bar(hwnd: HWND) {
    // A BOOL: four bytes, 1.
    let dark: u32 = 1;
    let set = |attribute, value: &u32| unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            attribute,
            std::ptr::from_ref(value).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, &dark);
    set(DWMWA_CAPTION_COLOR, &theme::CAPTION_COLORREF);
    set(DWMWA_BORDER_COLOR, &theme::BORDER_COLORREF);
    set(DWMWA_TEXT_COLOR, &theme::TITLE_TEXT_COLORREF);
}

/// A rectangle in device pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// Whether `other` lies inside this rectangle (a hundredth of a pixel of
    /// rounding allowed).
    #[cfg(test)]
    pub fn contains(&self, other: &RectF) -> bool {
        const E: f32 = 0.01;
        other.x >= self.x - E
            && other.y >= self.y - E
            && other.right() <= self.right() + E
            && other.bottom() <= self.bottom() + E
    }

    /// Whether the two share any area (touching edges do not count).
    #[cfg(test)]
    pub fn overlaps(&self, other: &RectF) -> bool {
        const E: f32 = 0.01;
        self.x < other.right() - E
            && other.x < self.right() - E
            && self.y < other.bottom() - E
            && other.y < self.bottom() - E
    }

    /// Whether point (`x`, `y`) lies in this rectangle (its right and bottom
    /// edges excluded).
    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// This rectangle with each side moved in by `by` (out when negative).
    pub fn inset(&self, by: f32) -> RectF {
        RectF::new(
            self.x + by,
            self.y + by,
            (self.w - 2.0 * by).max(0.0),
            (self.h - 2.0 * by).max(0.0),
        )
    }
}

/// The four pages of the left column, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageId {
    Play,
    GameSettings,
    Tools,
    Setup,
}

impl PageId {
    pub const ALL: [PageId; 4] = [
        PageId::Play,
        PageId::GameSettings,
        PageId::Tools,
        PageId::Setup,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PageId::Play => "Play",
            PageId::GameSettings => "Game settings",
            PageId::Tools => "Tools",
            PageId::Setup => "Setup",
        }
    }
}

/// The colour a piece of text is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Body,
    Muted,
    Good,
    Warn,
    Bad,
}

/// One line of a list: a label on the left, its value on the right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub value: String,
    pub tone: Tone,
}

impl Row {
    pub fn new(label: &str, value: impl Into<String>, tone: Tone) -> Self {
        Self {
            label: label.to_owned(),
            value: value.into(),
            tone,
        }
    }
}

/// Everything the pages show.
#[derive(Clone, Debug)]
pub struct Model {
    /// `logic::DARP_VERSION`.
    pub version: String,
    /// The System card: CPU, GPU, VRAM, RAM, upscaler, shader cache.
    pub system: Vec<Row>,
    /// The test-switch notice; `None` hides it.
    pub notice: Option<String>,
    /// The line under Play.
    pub status: String,
    /// How the last game started from this launcher went; `None` before any.
    pub last_session: Option<Summary>,
    /// Why the last press of Play started nothing (the pin check above all):
    /// shown whole on the Last session card in its place until Play is
    /// pressed again.
    pub refusal: Option<String>,
    /// The Game settings page's seven ◀ ▶ rows (`content::quick_rows`).
    pub quick: Vec<content::QuickRow>,
    /// There is no `settings.ini` yet: the page says how one is made.
    pub settings_missing: bool,
    /// The Tools page's rows (`content::tool_rows`).
    pub tools: Vec<content::ToolRow>,
    /// The Clear cache confirmation, shown on the Tools page in place of
    /// its rows (`content::clear_confirm`).
    pub confirm: Option<CardContent>,
    /// The Setup page.
    pub setup: content::SetupModel,
    /// The last result or refusal, on the page it belongs to.
    pub message: Option<Message>,
    /// A game started from this launcher is running (the launch sets it):
    /// Play is disabled, the controller is not read and nothing animates.
    pub running: bool,
    /// The page shown.
    pub page: PageId,
    /// The focused widget while its ring shows: after the keyboard or the
    /// controller moved it (a click hides the ring; see `focus::Focus`).
    pub focus: Option<widgets::WidgetId>,
    /// The mouse-hover highlights and how far each has faded in, 0..=1
    /// (`focus::Hover::amounts`).
    pub hover: Vec<(widgets::WidgetId, f32)>,
    /// The pressed look (the left button is down on it), faded the same way.
    pub pressed: Vec<(widgets::WidgetId, f32)>,
}

impl Model {
    /// Nothing to show yet, on `page`.
    pub fn new(page: PageId) -> Self {
        Self {
            version: String::new(),
            system: Vec::new(),
            notice: None,
            status: String::new(),
            last_session: None,
            refusal: None,
            quick: Vec::new(),
            settings_missing: false,
            tools: Vec::new(),
            confirm: None,
            setup: content::SetupModel::default(),
            message: None,
            running: false,
            page,
            focus: None,
            hover: Vec::new(),
            pressed: Vec::new(),
        }
    }
}

/// A line on one page: what an action did or why it did not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub page: PageId,
    pub text: String,
    pub tone: Tone,
}

impl Message {
    pub fn new(page: PageId, text: impl Into<String>, tone: Tone) -> Self {
        Self {
            page,
            text: text.into(),
            tone,
        }
    }
}

/// The variables the launcher always sets on the game itself
/// (`launch_command` in `main.rs`; a test there keeps the two the same). The notice leaves them out: a value of the user's for
/// one of them never reaches the game, so it is not a test switch the game
/// runs with.
pub const SET_BY_LAUNCHER: [&str; 10] = [
    "LARP_CACHE_DIR",
    "LARP_DATA_DIR",
    "LARP_DLSS_PATH",
    "LARP_FSR_PATH",
    "LARP_SHADER_REPLACE",
    "LARP_CONTROLS",
    "LARP_NO_MODS",
    "LARP_DISPLAY_MODE",
    "LARP_PIPELINE_WAIT_MS",
    "LARP_LOG",
];

/// Set by the launcher only when the user has not set it non-empty
/// (`logic::mfg_unlocker_env`): a value of the user's reaches the game.
const MFG_UNLOCKER: &str = "LARP_MFG_UNLOCKER";

/// Set by the launcher only when `<root>\controls.ini` is a file: otherwise a
/// value of the user's reaches the game.
const CONTROLS_INI: &str = "LARP_CONTROLS_INI";

/// The notice for `switches` (`env_rules::test_switches`, `NAME=value`):
/// `Test switch on: A=1, B=2` with only the switches the game would run with
/// (names in any case), or `None` when there are none. Left out are the
/// [`SET_BY_LAUNCHER`] names, `LARP_MFG_UNLOCKER` when it is blank (the
/// launcher then sets it), and `LARP_CONTROLS_INI` when `controls_ini_exists`
/// (`<root>\controls.ini` is a file, so the launcher sets it; read once at
/// start).
pub fn notice_text(switches: &[String], controls_ini_exists: bool) -> Option<String> {
    let shown: Vec<&str> = switches
        .iter()
        .map(String::as_str)
        .filter(|s| {
            let (name, value) = s.split_once('=').unwrap_or((s, ""));
            if name.eq_ignore_ascii_case(MFG_UNLOCKER) {
                return !value.trim().is_empty();
            }
            if name.eq_ignore_ascii_case(CONTROLS_INI) {
                return !controls_ini_exists;
            }
            !SET_BY_LAUNCHER
                .iter()
                .any(|own| own.eq_ignore_ascii_case(name))
        })
        .collect();
    (!shown.is_empty()).then(|| format!("Test switch on: {}", shown.join(", ")))
}

/// The notice split into its title, drawn in the display face, and the rest,
/// in the body face: `("Test switch on:", "A=1, B=2")`. Without a `": "` it is
/// all title.
pub fn split_notice(text: &str) -> (&str, &str) {
    match text.split_once(": ") {
        Some((title, rest)) => (&text[..title.len() + 1], rest),
        None => (text, ""),
    }
}

/// `93978` as `93,978`.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Dedicated video memory as the System card shows it.
pub fn vram_text(mib: u64) -> String {
    match mib {
        0 => "Unavailable".to_owned(),
        1..=1023 => format!("{mib} MB"),
        _ => format!("{:.0} GB", mib as f64 / 1024.0),
    }
}

/// The System card's six rows.
pub fn system_rows(
    cpu: Option<String>,
    gpu: Option<&GpuInfo>,
    ram: String,
    upscaler: UpscalerStatus,
    cache: CacheStatus,
) -> Vec<Row> {
    let known = |text: Option<String>| match text {
        Some(t) => (t, Tone::Body),
        None => ("Unavailable".to_owned(), Tone::Muted),
    };
    let (cpu, cpu_tone) = known(cpu);
    let (gpu_name, gpu_tone) = known(gpu.map(|g| g.name.clone()));
    let vram = gpu.map_or(0, |g| g.vram_mib);
    let vram_tone = if vram == 0 { Tone::Muted } else { Tone::Body };
    let ram_tone = if ram == "Unavailable" {
        Tone::Muted
    } else {
        Tone::Body
    };
    let (up, up_tone) = if upscaler.fsr_fg {
        ("FSR + frame generation", Tone::Good)
    } else if upscaler.fsr_upscaler {
        ("FSR", Tone::Good)
    } else if upscaler.dlss {
        ("DLSS", Tone::Good)
    } else {
        ("Not installed", Tone::Muted)
    };
    let (shaders, shader_tone) = if cache.pipeline_blobs == 0 {
        ("Empty · builds on first start".to_owned(), Tone::Muted)
    } else {
        (
            format!("{} blobs", thousands(cache.pipeline_blobs)),
            Tone::Body,
        )
    };
    vec![
        Row::new("CPU", cpu, cpu_tone),
        Row::new("GPU", gpu_name, gpu_tone),
        Row::new("VRAM", vram_text(vram), vram_tone),
        Row::new("RAM", ram, ram_tone),
        Row::new("Upscaler", up, up_tone),
        Row::new("Shader cache", shaders, shader_tone),
    ]
}

/// What a card shows: its title, text lines, and small buttons under them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardContent {
    pub title: String,
    pub title_tone: Tone,
    pub lines: Vec<(String, Tone)>,
    pub buttons: Vec<ButtonId>,
    /// Each line wraps onto as many rows as it needs; otherwise it takes one
    /// row and is cut with an ellipsis.
    pub wrap: bool,
}

/// Play time as the card shows it: `2 h 14 min`, `7 min`, `under a minute`.
pub fn played_text(played: Duration) -> String {
    let secs = played.as_secs();
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    match (h, m) {
        (0, 0) => "under a minute".to_owned(),
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// The Last session card. Before any game this run: a muted "No game played
/// yet this time". Unless it closed normally, its buttons: Open log (when
/// there is one), Zip logs, and Open dump folder when the game wrote a dump.
pub fn session_card(summary: Option<&Summary>) -> CardContent {
    let Some(s) = summary else {
        return CardContent {
            title: "Last session".to_owned(),
            title_tone: Tone::Muted,
            lines: vec![("No game played yet this time".to_owned(), Tone::Muted)],
            buttons: Vec::new(),
            wrap: false,
        };
    };
    let (tone, headline) = session::headline(s);
    let (title, title_tone) = match tone {
        session::Tone::Good => ("Last session", Tone::Muted),
        session::Tone::Warn => ("Last session", Tone::Warn),
        session::Tone::Bad => ("Last session ended badly", Tone::Bad),
    };
    let first = if let Exit::FailedToStart(_) = s.exit {
        headline
    } else {
        let mut chars = headline.chars();
        let headline: String = chars
            .next()
            .map(|c| c.to_lowercase().chain(chars).collect())
            .unwrap_or_default();
        let errors = match s.errors {
            Some(1) => "1 error".to_owned(),
            Some(n) => format!("{n} errors"),
            None => "log unavailable".to_owned(),
        };
        format!("{} · {headline} · {errors}", played_text(s.played))
    };
    let mut lines = vec![(first, Tone::Body)];
    if let Some(path) = &s.crash
        && let Some(dump) = path.file_name()
    {
        // A panic dump with a bad exit: the runtime writes two at most, so
        // the panic that ended the run may have none of its own.
        let what = if session::is_panic_dump(path) {
            "Last error report"
        } else {
            "Dump saved"
        };
        lines.push((format!("{what}: {}", dump.to_string_lossy()), Tone::Muted));
    }
    if let Some(backup) = &s.backup {
        let backup_tone = if backup.starts_with("Saves backed up") {
            Tone::Good
        } else if backup.starts_with("Backup FAILED") {
            Tone::Bad
        } else {
            Tone::Muted
        };
        lines.push((backup.clone(), backup_tone));
    }
    let mut buttons = Vec::new();
    if tone != session::Tone::Good {
        if s.log.is_some() {
            buttons.push(ButtonId::OpenLog);
        }
        buttons.push(ButtonId::ZipLogs);
        // Every dump the summary counted is in the logs folder.
        if s.crash.is_some() || s.stalls > 0 || s.recovered > 0 {
            buttons.push(ButtonId::OpenDumpFolder);
        }
    }
    CardContent {
        title: title.to_owned(),
        title_tone,
        lines,
        buttons,
        wrap: false,
    }
}

/// The Last session card while Play is refused (`Model::refusal`): an error
/// title and the whole message, wrapped, so a hash or a path is never cut.
pub fn refusal_card(text: &str) -> CardContent {
    CardContent {
        title: "Play was blocked".to_owned(),
        title_tone: Tone::Bad,
        lines: vec![(text.to_owned(), Tone::Body)],
        buttons: Vec::new(),
        wrap: true,
    }
}

/// Debug-build command-line choices (ignored in release builds): `--scale
/// <percent>` draws as if Windows were at that scaling, `--demo-session
/// clean|bad` fills the Last session card with a made-up summary, and
/// `--no-picture` makes the background picture fail to decode, to show the
/// fallback background.
#[cfg(debug_assertions)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DebugArgs {
    pub scale_percent: Option<u32>,
    pub demo_session: Option<DemoSession>,
    pub no_picture: bool,
}

#[cfg(debug_assertions)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemoSession {
    Clean,
    Bad,
}

/// Reads [`DebugArgs`] from the arguments after the program name; anything
/// else is ignored. A scale outside 50..=400 is ignored.
#[cfg(debug_assertions)]
pub fn parse_debug_args(args: impl IntoIterator<Item = String>) -> DebugArgs {
    let mut out = DebugArgs::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--scale" => {
                out.scale_percent = args
                    .next()
                    .and_then(|v| v.trim_end_matches('%').parse().ok())
                    .filter(|p| (50..=400).contains(p));
            }
            "--no-picture" => out.no_picture = true,
            "--demo-session" => {
                out.demo_session = match args.next().as_deref() {
                    Some("clean") => Some(DemoSession::Clean),
                    Some("bad") => Some(DemoSession::Bad),
                    _ => None,
                };
            }
            _ => {}
        }
    }
    out
}

/// A made-up summary for `--demo-session` (debug builds only).
#[cfg(debug_assertions)]
pub fn demo_summary(kind: DemoSession) -> Summary {
    use std::path::PathBuf;
    match kind {
        DemoSession::Clean => Summary {
            played: Duration::from_secs(2 * 3600 + 14 * 60),
            exit: Exit::Clean,
            errors: Some(0),
            stalls: 0,
            recovered: 0,
            crash: None,
            log: Some(PathBuf::from(r"logs\play-demo.log")),
            backup: Some(r"Saves backed up to backups\saves\play-demo".to_owned()),
        },
        DemoSession::Bad => Summary {
            played: Duration::from_secs(7 * 60 + 12),
            exit: Exit::Code(1),
            errors: Some(281),
            stalls: 0,
            recovered: 0,
            crash: Some(PathBuf::from(r"logs\larp-1765500000-4242-77-0-crash.dmp")),
            log: Some(PathBuf::from(r"logs\play-demo.log")),
            backup: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn notice_leaves_out_what_the_launcher_sets_and_joins_the_rest() {
        assert_eq!(notice_text(&[], false), None);
        let only_own = ["LARP_LOG=debug".to_owned(), "larp_no_mods=0".to_owned()];
        assert_eq!(notice_text(&only_own, false), None);
        assert_eq!(notice_text(&only_own, true), None);
        let mixed = [
            "LARP_CACHE_DIR=x".to_owned(),
            "LARP_D3D12_DRED=1".to_owned(),
            "LARP_EXPOSURE=0.5".to_owned(),
        ];
        assert_eq!(
            notice_text(&mixed, false).as_deref(),
            Some("Test switch on: LARP_D3D12_DRED=1, LARP_EXPOSURE=0.5")
        );
    }

    #[test]
    fn notice_shows_mfg_unlocker_when_the_user_set_it() {
        // The launcher leaves a non-empty value alone (`mfg_unlocker_env`).
        for set in ["LARP_MFG_UNLOCKER=1", "larp_mfg_unlocker= 0 "] {
            assert_eq!(
                notice_text(&[set.to_owned()], true).as_deref(),
                Some(format!("Test switch on: {set}").as_str())
            );
        }
        // Blank: the launcher sets its own value, so the user's never reaches the game.
        for blank in ["LARP_MFG_UNLOCKER=", "LARP_MFG_UNLOCKER=   "] {
            assert_eq!(notice_text(&[blank.to_owned()], false), None);
        }
    }

    #[test]
    fn notice_shows_controls_ini_only_without_a_controls_ini_file() {
        let set = ["LARP_CONTROLS_INI=pads\\mine.ini".to_owned()];
        assert_eq!(
            notice_text(&set, false).as_deref(),
            Some("Test switch on: LARP_CONTROLS_INI=pads\\mine.ini")
        );
        // `<root>\controls.ini` is a file: the launcher points the game at it.
        assert_eq!(notice_text(&set, true), None);
    }

    #[test]
    fn notice_still_hides_the_ten_the_launcher_always_sets() {
        for name in SET_BY_LAUNCHER {
            for exists in [false, true] {
                assert_eq!(notice_text(&[format!("{name}=x")], exists), None, "{name}");
            }
        }
        let with_other = [
            "LARP_PIPELINE_WAIT_MS=0".to_owned(),
            "LARP_D3D12_DRED=1".to_owned(),
        ];
        assert_eq!(
            notice_text(&with_other, false).as_deref(),
            Some("Test switch on: LARP_D3D12_DRED=1")
        );
    }

    #[test]
    fn notice_title_is_split_from_the_switches() {
        assert_eq!(
            split_notice("Test switch on: LARP_D3D12_DRED=1, LARP_X=a: b"),
            ("Test switch on:", "LARP_D3D12_DRED=1, LARP_X=a: b")
        );
        assert_eq!(split_notice("Something"), ("Something", ""));
    }

    #[test]
    fn system_rows_follow_the_reference_order_and_wording() {
        let gpu = GpuInfo {
            name: "AMD Radeon RX 9070 XT".to_owned(),
            vendor_id: 0x1002,
            vram_mib: 16_304,
        };
        let up = UpscalerStatus {
            fsr_upscaler: true,
            fsr_fg: true,
            dlss: false,
        };
        let cache = CacheStatus {
            pipeline_blobs: 93_978,
            dstorage_mb: 10,
        };
        let rows = system_rows(
            Some("AMD Ryzen 7 7800X3D".to_owned()),
            Some(&gpu),
            "48 GB DDR5".to_owned(),
            up,
            cache,
        );
        let text: Vec<(&str, &str)> = rows
            .iter()
            .map(|r| (r.label.as_str(), r.value.as_str()))
            .collect();
        assert_eq!(
            text,
            [
                ("CPU", "AMD Ryzen 7 7800X3D"),
                ("GPU", "AMD Radeon RX 9070 XT"),
                ("VRAM", "16 GB"),
                ("RAM", "48 GB DDR5"),
                ("Upscaler", "FSR + frame generation"),
                ("Shader cache", "93,978 blobs"),
            ]
        );
        assert_eq!(rows[4].tone, Tone::Good);

        let none = system_rows(
            None,
            None,
            "Unavailable".to_owned(),
            UpscalerStatus {
                fsr_upscaler: false,
                fsr_fg: false,
                dlss: false,
            },
            CacheStatus {
                pipeline_blobs: 0,
                dstorage_mb: 0,
            },
        );
        assert!(none.iter().all(|r| r.tone == Tone::Muted), "{none:?}");
        assert_eq!(none[2].value, "Unavailable");
        assert_eq!(thousands(7), "7");
        assert_eq!(thousands(1_000), "1,000");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(vram_text(512), "512 MB");
    }

    #[test]
    fn session_card_before_any_game_and_after_clean_and_bad_ones() {
        let empty = session_card(None);
        assert_eq!(
            empty.lines,
            [("No game played yet this time".to_owned(), Tone::Muted)]
        );
        assert!(empty.buttons.is_empty());

        let clean = Summary {
            played: Duration::from_secs(2 * 3600 + 14 * 60 + 5),
            exit: Exit::Clean,
            errors: Some(0),
            stalls: 0,
            recovered: 0,
            crash: None,
            log: None,
            backup: Some(r"Saves backed up to F:\b\play-1".to_owned()),
        };
        let card = session_card(Some(&clean));
        assert_eq!(card.title, "Last session");
        assert_eq!(card.lines[0].0, "2 h 14 min · closed normally · 0 errors");
        assert_eq!(card.lines[1].1, Tone::Good);
        assert!(card.buttons.is_empty());

        let bad = Summary {
            played: Duration::from_secs(7 * 60),
            exit: Exit::Code(3),
            errors: None,
            crash: Some(PathBuf::from(r"logs\larp-1-2-3-0-crash.dmp")),
            backup: None,
            ..clean
        };
        let card = session_card(Some(&bad));
        assert_eq!(card.title, "Last session ended badly");
        assert_eq!(card.title_tone, Tone::Bad);
        assert_eq!(card.lines[0].0, "7 min · crashed · log unavailable");
        assert_eq!(card.lines[1].0, "Dump saved: larp-1-2-3-0-crash.dmp");
        // No log to open; the dump is in the logs folder.
        assert_eq!(card.buttons, [ButtonId::ZipLogs, ButtonId::OpenDumpFolder]);
        assert_eq!(
            card.buttons.iter().map(|b| b.label()).collect::<Vec<_>>(),
            ["Zip logs", "Open dump folder"]
        );
        assert_eq!(played_text(Duration::from_secs(59)), "under a minute");
    }

    #[test]
    fn a_refusal_card_carries_the_whole_message_as_an_error() {
        let text = r"Launch blocked: cannot hash D:\Some very long folder\that goes on\bin\larp.exe: \
                    Access is denied. (os error 5)";
        let card = refusal_card(text);
        assert_eq!(card.title, "Play was blocked");
        assert_eq!(card.title_tone, Tone::Bad);
        assert_eq!(card.lines, [(text.to_owned(), Tone::Body)]);
        assert!(card.wrap, "the whole message is shown");
        assert!(card.buttons.is_empty());
        // The session cards and the confirmation keep one row a line.
        assert!(!session_card(None).wrap);
    }

    #[test]
    fn session_card_buttons_follow_the_tone_and_what_is_there() {
        let base = Summary {
            played: Duration::from_secs(60),
            exit: Exit::Clean,
            errors: Some(0),
            stalls: 0,
            recovered: 0,
            crash: None,
            log: Some(PathBuf::from(r"logs\play-1.log")),
            backup: None,
        };
        let buttons = |s: &Summary| session_card(Some(s)).buttons;
        // Closed normally: nothing to look at.
        assert!(buttons(&base).is_empty());
        // Stalled or recovered: its dumps are in the logs folder.
        for warn in [
            Summary {
                stalls: 1,
                ..base.clone()
            },
            Summary {
                recovered: 1,
                ..base.clone()
            },
        ] {
            assert_eq!(
                buttons(&warn),
                [
                    ButtonId::OpenLog,
                    ButtonId::ZipLogs,
                    ButtonId::OpenDumpFolder
                ]
            );
        }
        // A bad exit and no dump: the log and Zip logs.
        let code = Summary {
            exit: Exit::Code(3),
            ..base.clone()
        };
        assert_eq!(buttons(&code), [ButtonId::OpenLog, ButtonId::ZipLogs]);
        // A crash dump, and no log.
        let crash = Summary {
            exit: Exit::Code(3),
            crash: Some(PathBuf::from(r"logs\larp-1765500000-9428-100-0-crash.dmp")),
            log: None,
            ..base.clone()
        };
        let card = session_card(Some(&crash));
        assert_eq!(card.buttons, [ButtonId::ZipLogs, ButtonId::OpenDumpFolder]);
        assert_eq!(
            card.lines[1].0,
            "Dump saved: larp-1765500000-9428-100-0-crash.dmp"
        );
        // A bad exit that points at a panic dump: the runtime writes two at
        // most, so it is the last error report, not the crash's own dump.
        let panic = Summary {
            exit: Exit::Code(3),
            recovered: 2,
            crash: Some(PathBuf::from(r"logs\larp-1765500000-9428-100-1-panic.dmp")),
            ..base
        };
        let card = session_card(Some(&panic));
        assert_eq!(
            card.lines[1].0,
            "Last error report: larp-1765500000-9428-100-1-panic.dmp"
        );
        assert_eq!(
            card.buttons,
            [
                ButtonId::OpenLog,
                ButtonId::ZipLogs,
                ButtonId::OpenDumpFolder
            ]
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn debug_args_read_scale_and_demo_session_only() {
        let args = |list: &[&str]| parse_debug_args(list.iter().map(|s| s.to_string()));
        assert_eq!(args(&[]), DebugArgs::default());
        assert_eq!(args(&["--scale", "150"]).scale_percent, Some(150));
        assert_eq!(args(&["--scale", "150%"]).scale_percent, Some(150));
        assert_eq!(args(&["--scale", "9000"]).scale_percent, None);
        assert_eq!(args(&["--scale"]).scale_percent, None);
        assert_eq!(
            args(&["x", "--demo-session", "bad"]).demo_session,
            Some(DemoSession::Bad)
        );
        assert_eq!(args(&["--demo-session", "maybe"]).demo_session, None);
        assert!(!args(&["--scale", "150"]).no_picture);
        assert!(args(&["--no-picture"]).no_picture);
        assert!(args(&["--demo-session", "bad", "--no-picture"]).no_picture);
        assert_eq!(
            args(&["--demo-session", "bad", "--no-picture"]).demo_session,
            Some(DemoSession::Bad)
        );
    }
}
