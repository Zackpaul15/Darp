//! What the Game settings, Tools and Setup pages say: their rows, built from
//! the settings file, the environment and the launcher's busy work. Pure, so
//! it is tested here; `main.rs` reads the files and runs the actions.

use crate::cache_clear::ClearPlan;
use crate::env_rules::{EnvFix, env_fix};
use crate::settings_file::{Pick, SettingsFile};
use crate::settings_table::{QUICK_KEYS, Setting, find};

use super::widgets::ButtonId;
use super::{CardContent, Tone};

/// Under the Game settings box, always.
pub const APPLY_CAPTION: &str = "Changes apply the next time you press Play.";
/// The Game settings page when `settings.ini` is not there yet.
pub const NO_SETTINGS_FILE: &str = "Start the game once to create settings.ini";
/// A save refused because the file changed since it was read.
pub const RELOADED: &str = "settings.ini changed on disk; reloaded";

/// One ◀ ▶ row of the Game settings page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickRow {
    /// The setting's key in `settings.ini` (`settings_table`).
    pub key: &'static str,
    pub label: &'static str,
    /// What the game will use, as the file or the variable says it.
    pub value: String,
    /// A line under the row: who fixes it, or why the file is used.
    pub note: Option<(String, Tone)>,
    /// ◀ ▶ change it; otherwise it is shown only.
    pub editable: bool,
}

/// The seven quick rows (`QUICK_KEYS`) for `file` (`None`: there is no
/// `settings.ini`), with `env` reading one environment variable
/// (`env_rules::env_fix`).
pub fn quick_rows(
    file: Option<&SettingsFile>,
    env: impl Fn(&str) -> Option<String>,
) -> Vec<QuickRow> {
    QUICK_KEYS
        .iter()
        .filter_map(|&key| find(key))
        .map(|s| setting_row(s, file.map(|f| f.pick(s)), &env))
        .collect()
}

/// One ◀ ▶ row for `s` whose value is `pick` (`None`: there is no
/// `settings.ini`), as the Game settings page and the All graphics settings
/// window show it: a variable that fixes it makes it read-only, "Set by"; one
/// set to a value the game does not take leaves it to the file, with a note;
/// a value in the file the game does not take is shown as written, with a
/// note.
pub fn setting_row(
    s: &'static Setting,
    pick: Option<Pick>,
    env: &impl Fn(&str) -> Option<String>,
) -> QuickRow {
    let in_file = || {
        pick.as_ref()
            .map_or_else(|| "—".to_owned(), |p| pick_text(s, p))
    };
    let unknown_note = || match &pick {
        Some(Pick::Unknown(v)) => Some((
            format!("\"{v}\" is not a value the game takes; it uses default"),
            Tone::Warn,
        )),
        _ => None,
    };
    match env_fix(s, env) {
        EnvFix::Fixed { var, text } => QuickRow {
            key: s.key,
            label: s.label,
            value: text,
            note: Some((format!("Set by {var}"), Tone::Muted)),
            editable: false,
        },
        EnvFix::Ignored { var } => QuickRow {
            key: s.key,
            label: s.label,
            value: in_file(),
            note: Some((
                if pick.is_some() {
                    format!("{var} is set but not a valid value; the file is used")
                } else {
                    // No settings.ini yet: still say the variable does nothing.
                    format!("{var} is set but not a valid value; it is ignored")
                },
                Tone::Warn,
            )),
            editable: pick.is_some(),
        },
        _ => QuickRow {
            key: s.key,
            label: s.label,
            value: in_file(),
            note: unknown_note(),
            editable: pick.is_some(),
        },
    }
}

/// A setting's value as a row shows it.
pub fn pick_text(s: &Setting, pick: &Pick) -> String {
    match pick {
        Pick::Default | Pick::Missing => "default".to_owned(),
        Pick::Choice(i) => s
            .choices
            .get(*i)
            .map_or_else(String::new, |c| c.text.to_owned()),
        Pick::Unknown(v) => v.clone(),
    }
}

/// The text to write for `s` after stepping `step` (-1 or +1) from `pick`,
/// as the F10 menu steps: `default` first, then each choice, round again.
/// A value the game does not take, or no line, counts as `default`.
pub fn step_text(s: &Setting, pick: &Pick, step: i32) -> String {
    // 0 is `default`, i + 1 is choice i (larp-hle `settings/menu.rs`).
    let n = s.choices.len() as i64 + 1;
    let at = match pick {
        Pick::Choice(i) if *i < s.choices.len() => *i as i64 + 1,
        _ => 0,
    };
    match (at + i64::from(step)).rem_euclid(n) {
        0 => "default".to_owned(),
        i => s.choices[(i - 1) as usize].text.to_owned(),
    }
}

/// A Tools row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolId {
    BackUp,
    ViewSaves,
    OpenLogs,
    ZipLogs,
    F11Pictures,
    /// "FSR folder", or "Install FSR 4" while FSR 4 is missing.
    Fsr,
    ClearCache,
    CheckUpdates,
}

/// Work running off the window's thread; its row shows it and does nothing
/// until it ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Busy {
    /// The Back up saves row's backup runs (R8).
    pub backup: bool,
    /// A game runs: its saves are backed up when it closes, so Back up
    /// saves waits until then (R8: no two backups at once).
    pub game: bool,
    pub zip: bool,
    pub fsr: bool,
    /// Measuring the cache for the confirmation, or clearing it.
    pub clear: bool,
    pub update: bool,
}

/// One Tools row: icon (by `id`), label and its one-line note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolRow {
    pub id: ToolId,
    pub label: &'static str,
    pub note: &'static str,
    /// Its work is running: shown dimmed, a press does nothing.
    pub busy: bool,
}

/// The Tools rows in the agreed order.
pub fn tool_rows(fsr_ready: bool, busy: Busy) -> Vec<ToolRow> {
    let row = |id, label, note, working: Option<&'static str>| ToolRow {
        id,
        label,
        note: working.unwrap_or(note),
        busy: working.is_some(),
    };
    let when = |on: bool, text: &'static str| on.then_some(text);
    let (fsr_label, fsr_note) = if fsr_ready {
        ("FSR folder", "FSR 4 files are installed")
    } else {
        ("Install FSR 4", "FSR 4 files are missing")
    };
    vec![
        row(
            ToolId::BackUp,
            "Back up saves",
            "Copies the save folder now",
            when(busy.backup, "Backing up…")
                .or(when(busy.game, "Saves back up when the game closes")),
        ),
        row(
            ToolId::ViewSaves,
            "View saves",
            "Opens the backups folder",
            None,
        ),
        row(ToolId::OpenLogs, "Open logs", "Opens the logs folder", None),
        row(
            ToolId::ZipLogs,
            "Zip logs",
            "Packs logs to share",
            when(busy.zip, "Zipping…"),
        ),
        row(
            ToolId::F11Pictures,
            "F11 pictures",
            "Opens the marker pictures",
            None,
        ),
        row(
            ToolId::Fsr,
            fsr_label,
            fsr_note,
            when(busy.fsr, "Installing…"),
        ),
        row(
            ToolId::ClearCache,
            "Clear cache",
            "Shaders build again next start",
            when(busy.clear, "Working…"),
        ),
        row(
            ToolId::CheckUpdates,
            "Check updates",
            "Looks for a newer Darp",
            when(busy.update, "Checking…"),
        ),
    ]
}

/// `bytes` as the confirmation shows a size: `0 bytes`, `12.0 KB`,
/// `512.0 MB`, `5.7 GB` (1024-based).
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut size = bytes as f64 / 1024.0;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

/// The Clear cache confirmation: the folder, its size, where it is moved,
/// the earlier copy deleted, and that the next start takes longer. Its
/// buttons: Clear cache, Cancel.
pub fn clear_confirm(plan: &ClearPlan) -> CardContent {
    let name = |p: &std::path::Path| {
        p.file_name().map_or_else(
            || p.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        )
    };
    // The folder's own name first: a long path is cut at its end.
    let folder = match plan.target.parent() {
        Some(parent) => format!("Folder: {}, in {}", name(&plan.target), parent.display()),
        None => format!("Folder: {}", plan.target.display()),
    };
    let mut lines = vec![
        (folder, Tone::Body),
        (format!("Size: {}", size_text(plan.size_bytes)), Tone::Body),
        (
            format!("It is moved aside to {}.", name(&plan.aside)),
            Tone::Muted,
        ),
        (
            "It is kept until the next clear or until you delete it.".to_owned(),
            Tone::Muted,
        ),
    ];
    if !plan.previous.is_empty() {
        let names: Vec<String> = plan.previous.iter().map(|p| name(p)).collect();
        lines.push((
            format!(
                "Deletes the {} set aside before: {}",
                if names.len() == 1 { "copy" } else { "copies" },
                names.join(", ")
            ),
            Tone::Warn,
        ));
    }
    lines.push((
        "The next start rebuilds shaders and takes longer".to_owned(),
        Tone::Muted,
    ));
    CardContent {
        title: "Clear the shader cache?".to_owned(),
        title_tone: Tone::Warn,
        lines,
        buttons: vec![ButtonId::ClearConfirm, ButtonId::ClearCancel],
        wrap: false,
    }
}

/// A local time as `plan_clear` takes it: `yyyymmdd-hhmm`.
pub fn minute_stamp(year: u16, month: u16, day: u16, hour: u16, minute: u16) -> String {
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}")
}

/// The console preset given to the game (`--console`), as today's launcher
/// offers it; kept for this run only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preset {
    /// From the GPU's video memory (`logic::recommended_preset`).
    #[default]
    Auto,
    SeriesS,
    SeriesX,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Auto, Preset::SeriesS, Preset::SeriesX];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Auto => "Auto (recommended)",
            Preset::SeriesS => "Series S",
            Preset::SeriesX => "Series X",
        }
    }

    /// The runtime's `--console` value; `auto` is the recommended one.
    pub fn arg(self, auto: &'static str) -> &'static str {
        match self {
            Preset::Auto => auto,
            Preset::SeriesS => "series-s",
            Preset::SeriesX => "series-x",
        }
    }
}

/// The controls given to the game (`LARP_CONTROLS`), as today's launcher
/// offers them; kept for this run only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Controls {
    #[default]
    Auto,
    KeyboardMouse,
    Gamepad,
}

impl Controls {
    pub const ALL: [Controls; 3] = [Controls::Auto, Controls::KeyboardMouse, Controls::Gamepad];

    pub fn label(self) -> &'static str {
        match self {
            Controls::Auto => "Auto (KBM + Gamepad)",
            Controls::KeyboardMouse => "Keyboard & Mouse",
            Controls::Gamepad => "Gamepad Only",
        }
    }

    /// The `LARP_CONTROLS` value.
    pub fn arg(self) -> &'static str {
        match self {
            Controls::Auto => "auto",
            Controls::KeyboardMouse => "mnk",
            Controls::Gamepad => "pad",
        }
    }
}

/// The item `step` (-1 or +1) from `now` in `all`, round again.
pub fn step_in<T: Copy + PartialEq>(all: &[T], now: T, step: i32) -> T {
    let Some(at) = all.iter().position(|&x| x == now) else {
        return now;
    };
    all[(at as i64 + i64::from(step)).rem_euclid(all.len() as i64) as usize]
}

/// Which background picture is drawn (R40).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackgroundState {
    /// The built-in picture.
    #[default]
    Default,
    /// The owner's copy, `<root>\darp-background.<ext>`.
    Custom,
    /// A copy is there but could not be used: the built-in picture is drawn.
    CustomFailed,
}

impl BackgroundState {
    /// The Background picture row's value.
    pub fn text(self) -> &'static str {
        match self {
            BackgroundState::Default => "Default",
            BackgroundState::Custom => "Custom",
            BackgroundState::CustomFailed => "Custom (not usable)",
        }
    }
}

/// What the Setup page shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupModel {
    /// The game folder, as `game-dir.txt` names it.
    pub game_dir: Option<String>,
    pub preset: Preset,
    pub controls: Controls,
    pub background: BackgroundState,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn file(text: &str) -> SettingsFile {
        let dir =
            std::env::temp_dir().join(format!("darp-launcher-content-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("settings-{}.ini", text.len()));
        std::fs::write(&path, text).unwrap();
        let f = SettingsFile::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        f
    }

    fn vars<'a>(list: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            list.iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn quick_rows_show_file_values_and_env_locks() {
        let f = file(
            "[picture]\r\nresolution = 1440p\r\nframe_rate = 60\r\nupscaler = fsr ; mine\r\n\
             upscaler_mode = sideways\r\nhdr = default\r\n",
        );
        let rows = quick_rows(Some(&f), vars(&[]));
        // The seven quick settings, in their order, with the table's labels.
        assert_eq!(rows.iter().map(|r| r.key).collect::<Vec<_>>(), QUICK_KEYS);
        let shown: Vec<(&str, &str)> = rows.iter().map(|r| (r.label, r.value.as_str())).collect();
        assert_eq!(
            shown,
            [
                ("Resolution", "2560x1440"),
                ("Frame-rate cap", "60"),
                ("Upscaler", "fsr"),
                // Not a value the game takes: shown as written, with a note.
                ("Upscaler mode", "sideways"),
                // No line: the game's own value.
                ("Upscaler sharpening", "default"),
                ("Frame generation", "default"),
                ("HDR10 output", "default"),
            ]
        );
        assert!(rows.iter().all(|r| r.editable), "{rows:#?}");
        assert!(rows[3].note.is_some(), "an unknown value is explained");
        assert!(
            rows.iter()
                .enumerate()
                .all(|(i, r)| i == 3 || r.note.is_none())
        );

        // A variable the game takes fixes the row: read-only, "Set by".
        let env = [("LARP_FRAME_RATE", " 120 "), ("LARP_UPSCALER", "turbo")];
        let rows = quick_rows(Some(&f), vars(&env));
        let rate = &rows[1];
        assert_eq!(rate.value, "120");
        assert!(!rate.editable);
        assert_eq!(
            rate.note,
            Some(("Set by LARP_FRAME_RATE".to_owned(), Tone::Muted))
        );
        // One it does not take leaves the row to the file, with the Task 4 note.
        let up = &rows[2];
        assert_eq!(up.value, "fsr");
        assert!(up.editable);
        assert_eq!(
            up.note,
            Some((
                "LARP_UPSCALER is set but not a valid value; the file is used".to_owned(),
                Tone::Warn
            ))
        );
        // The output size: LARP_NATIVE_SIZE is looked at before LARP_RESOLUTION.
        let env = [("LARP_NATIVE_SIZE", "1080p"), ("LARP_RESOLUTION", "4k")];
        let rows = quick_rows(Some(&f), vars(&env));
        assert_eq!(rows[0].value, "1080p");
        assert_eq!(rows[0].note.as_ref().unwrap().0, "Set by LARP_NATIVE_SIZE");

        // No file: every row is shown, none can be changed.
        let rows = quick_rows(None, vars(&env));
        assert_eq!(rows.len(), 7);
        assert!(rows.iter().all(|r| !r.editable), "{rows:#?}");
        // A variable still says what the game will use.
        assert_eq!(rows[0].value, "1080p");
        assert_eq!(rows[1].value, "—");
    }

    #[test]
    fn an_ignored_variable_is_noted_without_a_settings_file() {
        let rows = quick_rows(None, vars(&[("LARP_UPSCALER", "turbo")]));
        let up = &rows[2];
        assert_eq!(up.key, "upscaler");
        assert_eq!(up.value, "—");
        assert!(!up.editable);
        assert_eq!(
            up.note,
            Some((
                "LARP_UPSCALER is set but not a valid value; it is ignored".to_owned(),
                Tone::Warn
            ))
        );
    }

    #[test]
    fn stepping_a_row_cycles_choices_and_default() {
        let rate = find("frame_rate").unwrap(); // 30 40 60 120 240
        assert_eq!(step_text(rate, &Pick::Default, 1), "30");
        assert_eq!(step_text(rate, &Pick::Default, -1), "240");
        assert_eq!(step_text(rate, &Pick::Choice(0), -1), "default");
        assert_eq!(step_text(rate, &Pick::Choice(2), 1), "120");
        assert_eq!(step_text(rate, &Pick::Choice(4), 1), "default");
        // What the game does not take, and no line, count as default.
        assert_eq!(step_text(rate, &Pick::Unknown("7".into()), 1), "30");
        assert_eq!(step_text(rate, &Pick::Missing, -1), "240");
        // Round the whole way in both directions.
        let hdr = find("hdr").unwrap();
        let mut pick = Pick::Default;
        let mut seen = Vec::new();
        for _ in 0..3 {
            let text = step_text(hdr, &pick, 1);
            pick = crate::settings_file::parse_choice(hdr, &text);
            seen.push(text);
        }
        assert_eq!(seen, ["off", "on", "default"]);
        assert_eq!(pick_text(hdr, &Pick::Choice(1)), "on");
        assert_eq!(pick_text(hdr, &Pick::Missing), "default");
        // The setup rows step the same way.
        assert_eq!(step_in(&Preset::ALL, Preset::Auto, 1), Preset::SeriesS);
        assert_eq!(step_in(&Preset::ALL, Preset::Auto, -1), Preset::SeriesX);
        assert_eq!(
            step_in(&Controls::ALL, Controls::Gamepad, 1),
            Controls::Auto
        );
        assert_eq!(Preset::SeriesX.arg("series-s"), "series-x");
        assert_eq!(Preset::Auto.arg("series-s"), "series-s");
        assert_eq!(Controls::KeyboardMouse.arg(), "mnk");
    }

    #[test]
    fn tools_rows_in_agreed_order() {
        let labels = |rows: &[ToolRow]| rows.iter().map(|r| r.label).collect::<Vec<_>>();
        let rows = tool_rows(true, Busy::default());
        assert_eq!(
            labels(&rows),
            [
                "Back up saves",
                "View saves",
                "Open logs",
                "Zip logs",
                "F11 pictures",
                "FSR folder",
                "Clear cache",
                "Check updates"
            ]
        );
        assert_eq!(
            rows.iter().map(|r| r.note).collect::<Vec<_>>(),
            [
                "Copies the save folder now",
                "Opens the backups folder",
                "Opens the logs folder",
                "Packs logs to share",
                "Opens the marker pictures",
                "FSR 4 files are installed",
                "Shaders build again next start",
                "Looks for a newer Darp"
            ]
        );
        assert!(rows.iter().all(|r| !r.busy));
        // Without FSR 4 the row installs it, as today.
        assert_eq!(tool_rows(false, Busy::default())[5].label, "Install FSR 4");
        // Any backup running (the row's own, or a game's, backed up when it
        // closes) makes the Back up row busy (R8); the others stay usable.
        let rows = tool_rows(
            true,
            Busy {
                backup: true,
                ..Busy::default()
            },
        );
        assert!(rows[0].busy);
        assert_eq!(rows[0].note, "Backing up…");
        assert!(rows[1..].iter().all(|r| !r.busy));
        let rows = tool_rows(
            true,
            Busy {
                game: true,
                ..Busy::default()
            },
        );
        assert!(rows[0].busy);
        assert_eq!(rows[0].note, "Saves back up when the game closes");
        assert!(rows[1..].iter().all(|r| !r.busy));
        let rows = tool_rows(
            true,
            Busy {
                clear: true,
                zip: true,
                ..Busy::default()
            },
        );
        let busy: Vec<ToolId> = rows.iter().filter(|r| r.busy).map(|r| r.id).collect();
        assert_eq!(busy, [ToolId::ZipLogs, ToolId::ClearCache]);
    }

    #[test]
    fn clear_cache_confirmation_text_names_target_size_and_previous() {
        let plan = ClearPlan {
            target: PathBuf::from(r"D:\Darp\cache\pipelines"),
            aside: PathBuf::from(r"D:\Darp\cache\pipelines-cleared-20261212-1430"),
            previous: vec![PathBuf::from(
                r"D:\Darp\cache\pipelines-cleared-20261201-0900",
            )],
            size_bytes: 6_120_328_397,
            keeps_seed_link: false,
            root: PathBuf::from(r"D:\Darp"),
            cache_dir: PathBuf::from(r"D:\Darp\cache"),
        };
        let card = clear_confirm(&plan);
        assert_eq!(card.title, "Clear the shader cache?");
        let text: Vec<&str> = card.lines.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(
            text,
            [
                r"Folder: pipelines, in D:\Darp\cache",
                "Size: 5.7 GB",
                "It is moved aside to pipelines-cleared-20261212-1430.",
                "It is kept until the next clear or until you delete it.",
                "Deletes the copy set aside before: pipelines-cleared-20261201-0900",
                "The next start rebuilds shaders and takes longer",
            ]
        );
        assert_eq!(card.lines[4].1, Tone::Warn);
        assert_eq!(
            card.buttons,
            [ButtonId::ClearConfirm, ButtonId::ClearCancel]
        );

        // No earlier copy: that line is left out; every earlier copy is named.
        let none = clear_confirm(&ClearPlan {
            previous: Vec::new(),
            ..plan.clone()
        });
        assert_eq!(none.lines.len(), 5);
        let two = clear_confirm(&ClearPlan {
            previous: vec![
                PathBuf::from(r"D:\a-cleared-1"),
                PathBuf::from(r"D:\a-cleared-2"),
            ],
            ..plan
        });
        assert_eq!(
            two.lines[4].0,
            "Deletes the copies set aside before: a-cleared-1, a-cleared-2"
        );

        assert_eq!(size_text(0), "0 bytes");
        assert_eq!(size_text(1023), "1023 bytes");
        assert_eq!(size_text(12 * 1024), "12.0 KB");
        assert_eq!(size_text(512 * 1024 * 1024), "512.0 MB");
    }

    #[test]
    fn minute_stamp_is_local_yyyymmdd_hhmm() {
        // R21: plan_clear takes the local time in this form.
        assert_eq!(minute_stamp(2026, 12, 12, 9, 5), "20261212-0905");
        assert_eq!(minute_stamp(2027, 1, 3, 23, 59), "20270103-2359");
    }
}
