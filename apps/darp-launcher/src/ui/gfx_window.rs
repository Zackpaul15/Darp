//! The All graphics settings window: every option of `settings.ini` in two
//! groups, "Picture" and "Untested (effect on this PC not known)", each an
//! ◀ ▶ row; the selected row's description at the right; Reset, Cancel and
//! Save. Changes are held until Save writes them (`procs::guard` asked
//! before and right before the write; `SettingsFile::save`).
//!
//! [`Sheet`] and [`GfxModel`] are pure and tested here; [`open`] makes the
//! window, owned by the launcher's, which stays disabled while it is open.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Instant;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VK_NEXT, VK_PRIOR, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetForegroundWindow,
    GetWindowRect, IDC_ARROW, IsIconic, KillTimer, LoadCursorW, MINMAXINFO, PostMessageW,
    RegisterClassExW, SIZE_MINIMIZED, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
    SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_DPICHANGED,
    WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_CAPTION,
    WS_EX_DLGMODALFRAME, WS_SYSMENU, WS_THICKFRAME,
};
use windows::core::{PCWSTR, w};

use crate::actions::{CHANGING_SETTINGS, Guard};
use crate::env_rules::{EnvFix, env_fix};
use crate::procs;
use crate::settings_file::{Pick, SaveError, SettingsFile, parse_choice};
use crate::settings_table::{Page, SETTINGS, Setting, TargetKind};

use super::content::{self, NO_SETTINGS_FILE, QuickRow, step_text};
use super::d2d::{Painted, Renderer};
use super::focus::{Hover, Nav, key_to_nav};
use super::gamepad::{POLL_MS, Pad};
use super::pages::{arrow_step_at, arrow_value_rect, unit_for};
use super::theme::{self as t, GFX_HEIGHT, GFX_MIN_HEIGHT, GFX_MIN_WIDTH, GFX_WIDTH};
use super::widgets::{ButtonId, GfxPart, TextStyle, Widget, WidgetId, WidgetKind};
use super::{RectF, Tone, dress_title_bar};

/// The list's groups, in their order: the options of each page, under its
/// heading.
pub const GROUPS: [(Page, &str); 2] = [
    (Page::Picture, "Picture"),
    (Page::Untested, "Untested (effect on this PC not known)"),
];

pub const TITLE: &str = "Graphics settings";
/// Short enough to show whole at the smallest size (700 DIPs wide).
pub const SUBTITLE: &str = "Saved to settings.ini on Save, only while the game is closed.";
/// When a change reaches the game: the launcher always says the next launch
/// (what the F10 menu does is named only in a setting's description).
pub const APPLIES: &str = "Applies at next launch";

/// Sent to the owner: settings.ini was written; read it again (R12).
pub const WM_SETTINGS_SAVED: u32 = WM_APP + 3;
/// Sent to the owner after the window closed; `wparam` 1 when a key or the
/// controller closed it (the focus ring then shows on the owner's button).
pub const WM_SETTINGS_CLOSED: u32 = WM_APP + 4;

/// The options in the window's order: each group's, in the table's order.
pub fn ordered() -> Vec<&'static Setting> {
    GROUPS
        .iter()
        .flat_map(|&(page, _)| SETTINGS.iter().filter(move |s| s.page == page))
        .collect()
}

/// Reset's button for `s`: "the game's own value" for a field of the
/// title's own settings, "Darp's default" for every other kind.
pub fn reset_button(s: &Setting) -> ButtonId {
    if s.target == TargetKind::Field {
        ButtonId::ResetGame
    } else {
        ButtonId::ResetDarp
    }
}

/// Reads one environment variable (`env_rules::env_fix`).
pub type Env = Box<dyn Fn(&str) -> Option<String>>;

/// `settings.ini` as read, and the changes held until Save.
pub struct Sheet {
    path: PathBuf,
    /// `None`: not there, or not readable.
    file: Option<SettingsFile>,
    /// There is no `settings.ini` yet.
    missing: bool,
    /// The rows' options ([`ordered`]).
    settings: Vec<&'static Setting>,
    /// Each row's value to write, as its text; `None`: as in the file.
    edits: Vec<Option<String>>,
    env: Env,
    /// The last result or refusal.
    pub message: Option<(String, Tone)>,
}

impl Sheet {
    /// The file at `path`, read now; `env` reads one environment variable.
    pub fn open(path: PathBuf, env: Env) -> Self {
        let settings = ordered();
        let mut sheet = Self {
            path,
            file: None,
            missing: false,
            edits: vec![None; settings.len()],
            settings,
            env,
            message: None,
        };
        sheet.read();
        sheet
    }

    /// Reads the file again. One that is there but cannot be read is said so.
    fn read(&mut self) {
        match SettingsFile::read(&self.path) {
            Ok(file) => {
                self.file = Some(file);
                self.missing = false;
            }
            Err(e) => {
                self.file = None;
                self.missing = e.kind() == std::io::ErrorKind::NotFound;
                if !self.missing {
                    self.message = Some((format!("Could not read settings.ini: {e}"), Tone::Bad));
                }
            }
        }
    }

    /// Reads the file again when nothing is held (the F10 menu may have
    /// changed it); with changes held, the file stays as read, so Save still
    /// refuses to write over a newer one.
    pub fn reload_if_unchanged(&mut self) {
        if self.changes() == 0 {
            self.read();
        }
    }

    pub fn missing(&self) -> bool {
        self.missing
    }

    pub fn len(&self) -> usize {
        self.settings.len()
    }

    pub fn setting(&self, i: usize) -> &'static Setting {
        self.settings[i]
    }

    /// Row `i`'s index by its key.
    pub fn index_of(&self, key: &str) -> Option<usize> {
        self.settings.iter().position(|s| s.key == key)
    }

    /// Row `i`'s value as the game would take it after Save; `None` without
    /// a file.
    fn pick(&self, i: usize) -> Option<Pick> {
        let file = self.file.as_ref()?;
        let s = self.settings[i];
        Some(match &self.edits[i] {
            Some(text) => parse_choice(s, text),
            None => file.pick(s),
        })
    }

    /// Row `i` as shown (`content::setting_row`), with its held change.
    pub fn row(&self, i: usize) -> QuickRow {
        content::setting_row(self.settings[i], self.pick(i), &self.env)
    }

    pub fn rows(&self) -> Vec<QuickRow> {
        (0..self.len()).map(|i| self.row(i)).collect()
    }

    /// Row `i` holds a change not saved yet.
    pub fn is_changed(&self, i: usize) -> bool {
        self.edits.get(i).is_some_and(Option::is_some)
    }

    /// How many rows hold a change.
    pub fn changes(&self) -> usize {
        self.edits.iter().filter(|e| e.is_some()).count()
    }

    /// Holds `text` for row `i`, or nothing when the game would take the
    /// same as the file says (no line counts as `default`).
    fn hold(&mut self, i: usize, text: String) {
        let Some(file) = &self.file else { return };
        let s = self.settings[i];
        let same = |p: Pick| if p == Pick::Missing { Pick::Default } else { p };
        self.edits[i] = (same(parse_choice(s, &text)) != same(file.pick(s))).then_some(text);
    }

    /// Steps row `i` by `step` (-1 or +1), as the F10 menu steps; nothing
    /// for a row that cannot be changed.
    pub fn step(&mut self, i: usize, step: i32) {
        if i >= self.len() || !self.row(i).editable {
            return;
        }
        let Some(now) = self.pick(i) else { return };
        let text = step_text(self.settings[i], &now, step);
        self.hold(i, text);
        self.message = None;
    }

    /// Row `i` to `default`: the game's own value for a field of the
    /// title's settings, Darp's for the rest. A row that cannot be changed
    /// says why.
    pub fn reset(&mut self, i: usize) {
        if i >= self.len() {
            return;
        }
        let row = self.row(i);
        if !row.editable {
            self.message = Some(match env_fix(self.settings[i], &self.env) {
                EnvFix::Fixed { var, .. } => (
                    format!("{var} sets {}; it cannot be changed here.", row.label),
                    Tone::Warn,
                ),
                _ => (NO_SETTINGS_FILE.to_owned(), Tone::Warn),
            });
            return;
        }
        self.hold(i, "default".to_owned());
        self.message = None;
    }

    /// Drops every change held.
    pub fn cancel(&mut self) {
        self.edits.iter_mut().for_each(|e| *e = None);
        self.message = None;
    }

    /// Writes the changes held, unless a game runs (`guard`, asked before
    /// and right before the write); then reads the file again (R12). `true`
    /// when the file was written.
    ///
    /// A file changed since it was read (the F10 menu saved) is not written
    /// over: it is read again, and each change is held again on it. A change
    /// the file now has drops out; the rest stay held for the next Save, and
    /// every row not changed here shows the file's new value. A refusal or a
    /// write error keeps the changes as they are.
    pub fn save(&mut self, guard: impl Guard) -> bool {
        if let Err(e) = guard(CHANGING_SETTINGS) {
            self.message = Some((e, Tone::Bad));
            return false;
        }
        let Some(file) = &self.file else {
            self.message = Some((NO_SETTINGS_FILE.to_owned(), Tone::Warn));
            return false;
        };
        let n = self.changes();
        if n == 0 {
            self.message = Some((
                "Nothing to save: no setting was changed.".to_owned(),
                Tone::Muted,
            ));
            return false;
        }
        let mut out = file.clone();
        for (s, edit) in self.settings.iter().zip(&self.edits) {
            if let Some(text) = edit {
                out.set(s.key, text);
            }
        }
        // The game may have started since: ask again right before writing.
        if let Err(e) = guard(CHANGING_SETTINGS) {
            self.message = Some((e, Tone::Bad));
            return false;
        }
        match out.save(&self.path) {
            Ok(()) => {
                self.cancel();
                self.read();
                if self.file.is_some() {
                    let plural = if n == 1 { "" } else { "s" };
                    self.message = Some((
                        format!("Saved {n} change{plural} to settings.ini."),
                        Tone::Good,
                    ));
                }
                true
            }
            Err(SaveError::ChangedSinceRead) => {
                let held = std::mem::replace(&mut self.edits, vec![None; self.settings.len()]);
                self.message = None;
                self.read();
                if self.file.is_none() {
                    // Gone or unreadable now: there is nothing to hold the
                    // changes against.
                    if self.message.is_none() {
                        self.message = Some((
                            "settings.ini changed on disk and is gone; your changes were not saved."
                                .to_owned(),
                            Tone::Warn,
                        ));
                    }
                    return false;
                }
                for (i, edit) in held.into_iter().enumerate() {
                    if let Some(text) = edit {
                        self.hold(i, text);
                    }
                }
                self.message = Some((changed_on_disk(self.changes()), Tone::Warn));
                false
            }
            Err(SaveError::Io(e)) => {
                self.message = Some((format!("Could not save settings.ini: {e}"), Tone::Bad));
                false
            }
        }
    }
}

/// What Save says when settings.ini changed on disk since it was read and
/// `held` changes are still held against the file as it is now.
fn changed_on_disk(held: usize) -> String {
    const HEAD: &str = "settings.ini changed on disk (F10?); reloaded.";
    match held {
        0 => format!("{HEAD} It already has your changes."),
        1 => format!("{HEAD} 1 change is still held; check it and press Save again."),
        n => format!("{HEAD} {n} changes are still held; check them and press Save again."),
    }
}

/// One line of the list: a group's heading (its index in [`GROUPS`]), or
/// row `i`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Heading(usize),
    Row(usize),
}

/// Where the focus is: on the selected row, or on a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Row,
    Reset,
    Cancel,
    Save,
}

/// What a step of navigation, or a click, asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    None,
    /// Step row `i` by -1 or +1.
    Step(usize, i32),
    /// Reset the selected row.
    Reset,
    Save,
    /// Cancel: close, dropping the changes.
    Close,
}

/// What the window does after [`GfxModel::run`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    Stay,
    /// Written: the owner reads the file again too (R12).
    Saved,
    /// Closed, changes dropped.
    Close,
}

/// Everything the window shows.
pub struct GfxModel {
    pub sheet: Sheet,
    /// The row whose description is shown and that Reset changes.
    pub selected: usize,
    pub focus: Spot,
    /// The focus ring shows (a key or the controller moved the focus last).
    pub focus_visible: bool,
    /// The first entry shown in the list.
    pub scroll: usize,
    pub hover: Vec<(WidgetId, f32)>,
    pub pressed: Vec<(WidgetId, f32)>,
}

impl GfxModel {
    pub fn new(sheet: Sheet) -> Self {
        Self {
            sheet,
            selected: 0,
            focus: Spot::Row,
            focus_visible: false,
            scroll: 0,
            hover: Vec::new(),
            pressed: Vec::new(),
        }
    }

    /// Each group's heading, then its rows.
    pub fn entries(&self) -> Vec<Entry> {
        let mut out = Vec::with_capacity(self.sheet.len() + GROUPS.len());
        let mut i = 0;
        for (g, &(page, _)) in GROUPS.iter().enumerate() {
            out.push(Entry::Heading(g));
            while i < self.sheet.len() && self.sheet.setting(i).page == page {
                out.push(Entry::Row(i));
                i += 1;
            }
        }
        out
    }

    /// Moves the focus for `nav`, and says what to do:
    /// - in the list, Up and Down select the row above or below (round
    ///   again), Left and Right step it, Activate steps it on;
    /// - on the buttons, the arrows move between Reset (above) and Cancel
    ///   and Save (below); Up or Left from Reset goes back to the list;
    /// - Tab (RB, LB) goes between the list and Save;
    /// - Back (Esc, B) closes.
    pub fn apply(&mut self, nav: Nav) -> Command {
        let n = self.sheet.len();
        if n == 0 {
            return if nav == Nav::Back {
                Command::Close
            } else {
                Command::None
            };
        }
        let i = self.selected.min(n - 1);
        let to = |spot| (Some(spot), Command::None);
        let (spot, command) = match (self.focus, nav) {
            (_, Nav::Back) => (None, Command::Close),
            (Spot::Row, Nav::NextTab | Nav::PrevTab) => to(Spot::Save),
            (_, Nav::NextTab | Nav::PrevTab) => to(Spot::Row),
            (Spot::Row, Nav::Up) => {
                self.selected = if i == 0 { n - 1 } else { i - 1 };
                (None, Command::None)
            }
            (Spot::Row, Nav::Down) => {
                self.selected = if i + 1 == n { 0 } else { i + 1 };
                (None, Command::None)
            }
            (Spot::Row, Nav::Left) => (None, Command::Step(i, -1)),
            (Spot::Row, Nav::Right | Nav::Activate) => (None, Command::Step(i, 1)),
            (Spot::Reset, Nav::Activate) => (None, Command::Reset),
            (Spot::Cancel, Nav::Activate) => (None, Command::Close),
            (Spot::Save, Nav::Activate) => (None, Command::Save),
            (Spot::Reset, Nav::Up | Nav::Left) => to(Spot::Row),
            (Spot::Reset, Nav::Down | Nav::Right) => to(Spot::Cancel),
            (Spot::Cancel | Spot::Save, Nav::Up) => to(Spot::Reset),
            (Spot::Cancel, Nav::Left) => to(Spot::Reset),
            (Spot::Cancel, Nav::Right) => to(Spot::Save),
            (Spot::Save, Nav::Left) => to(Spot::Cancel),
            (Spot::Cancel | Spot::Save, Nav::Down) | (Spot::Save, Nav::Right) => {
                (None, Command::None)
            }
        };
        if let Some(spot) = spot {
            self.focus = spot;
        }
        command
    }

    /// Does `command`; Save asks `guard` (`procs::guard`).
    pub fn run(&mut self, command: Command, guard: impl Guard) -> After {
        match command {
            Command::None => After::Stay,
            Command::Step(i, step) => {
                self.sheet.step(i, step);
                After::Stay
            }
            Command::Reset => {
                self.sheet.reset(self.selected);
                After::Stay
            }
            Command::Save => {
                if self.sheet.save(guard) {
                    After::Saved
                } else {
                    After::Stay
                }
            }
            Command::Close => {
                self.sheet.cancel();
                After::Close
            }
        }
    }

    /// Selects row `i` (a click), with the focus on it.
    pub fn select(&mut self, i: usize) {
        self.selected = i.min(self.sheet.len().saturating_sub(1));
        self.focus = Spot::Row;
    }

    /// The focused widget.
    pub fn focused(&self) -> Option<WidgetId> {
        let s = self.selected_setting()?;
        Some(match self.focus {
            Spot::Row => WidgetId::Setting(s.key),
            Spot::Reset => WidgetId::Button(reset_button(s)),
            Spot::Cancel => WidgetId::Button(ButtonId::GfxCancel),
            Spot::Save => WidgetId::Button(ButtonId::GfxSave),
        })
    }

    fn selected_setting(&self) -> Option<&'static Setting> {
        let n = self.sheet.len();
        (n > 0).then(|| self.sheet.setting(self.selected.min(n - 1)))
    }

    /// Each entry's height in device pixels.
    fn heights(&self, entries: &[Entry], rows: &[QuickRow], u: f32) -> Vec<f32> {
        entries
            .iter()
            .map(|e| match e {
                Entry::Heading(_) => t::GFX_HEADING_H * u,
                Entry::Row(i) => row_height(rows[*i].note.is_some(), u),
            })
            .collect()
    }

    /// Scrolls the list so the selected row shows (with its group's heading
    /// when it is the group's first row).
    pub fn follow(&mut self, client: RectF, dpi: f32) {
        let u = unit(client, dpi);
        let view = frame(client, u, ButtonId::ResetGame).rows.h;
        let entries = self.entries();
        let heights = self.heights(&entries, &self.sheet.rows(), u);
        let Some(at) = entries.iter().position(|e| *e == Entry::Row(self.selected)) else {
            return;
        };
        let mut first = self.scroll.min(last_first(&heights, view));
        let top = if at > 0 && matches!(entries[at - 1], Entry::Heading(_)) {
            at - 1
        } else {
            at
        };
        if top < first {
            first = top;
        } else {
            while first < at && heights[first..=at].iter().sum::<f32>() > view + 0.01 {
                first += 1;
            }
        }
        self.scroll = first;
    }

    /// Scrolls the list by `by` entries (the mouse wheel), the selection
    /// left where it is.
    pub fn wheel(&mut self, by: i32, client: RectF, dpi: f32) {
        let u = unit(client, dpi);
        let view = frame(client, u, ButtonId::ResetGame).rows.h;
        let entries = self.entries();
        let heights = self.heights(&entries, &self.sheet.rows(), u);
        let last = last_first(&heights, view) as i64;
        self.scroll = (self.scroll as i64 + i64::from(by)).clamp(0, last) as usize;
    }

    /// Selects the row a list's height away (PageUp `-1`, PageDown `+1`).
    pub fn page(&mut self, dir: i32, client: RectF, dpi: f32) {
        let u = unit(client, dpi);
        let view = frame(client, u, ButtonId::ResetGame).rows.h;
        let per = row_height(false, u).max(1.0);
        let step = ((view / per).floor() as i64 - 1).max(1);
        let last = self.sheet.len().saturating_sub(1) as i64;
        self.selected = (self.selected as i64 + i64::from(dir) * step).clamp(0, last) as usize;
        self.focus = Spot::Row;
        self.follow(client, dpi);
    }

    /// Every widget of the window for a client area of `client` device
    /// pixels at `dpi`.
    pub fn layout(&self, client: RectF, dpi: f32) -> Vec<Widget> {
        let u = unit(client, dpi);
        let Some(setting) = self.selected_setting() else {
            return Vec::new();
        };
        let selected = self.selected.min(self.sheet.len() - 1);
        let reset = reset_button(setting);
        let f = frame(client, u, reset);
        let text = |id, rect, text: &str, style| {
            Widget::new(
                WidgetId::Gfx(id),
                rect,
                WidgetKind::Text {
                    text: text.to_owned(),
                    style,
                },
            )
        };
        let mut out = vec![
            text(GfxPart::Title, f.title, TITLE, TextStyle::WindowTitle),
            text(GfxPart::Subtitle, f.subtitle, SUBTITLE, TextStyle::Caption),
            Widget::new(
                WidgetId::Gfx(GfxPart::List),
                f.list,
                WidgetKind::Glass {
                    title: String::new(),
                },
            ),
        ];

        // The rows that fit, from the first scrolled to.
        let entries = self.entries();
        let rows = self.sheet.rows();
        let heights = self.heights(&entries, &rows, u);
        let first = self.scroll.min(last_first(&heights, f.rows.h));
        let mut y = f.rows.y;
        for (k, (entry, &h)) in entries.iter().zip(&heights).enumerate().skip(first) {
            if y + h > f.rows.bottom() + 0.01 {
                break;
            }
            match *entry {
                Entry::Heading(g) => {
                    let title_h = t::CARD_TITLE_H * u;
                    let x = f.rows.x + t::ROW_INSET * u;
                    out.push(text(
                        GfxPart::Heading(g),
                        RectF::new(
                            x,
                            y + h - title_h - t::CARD_TITLE_GAP * u,
                            (f.rows.right() - x).max(0.0),
                            title_h,
                        ),
                        GROUPS[g].1,
                        TextStyle::Heading,
                    ));
                }
                Entry::Row(i) => {
                    let row = &rows[i];
                    out.push(Widget::new(
                        WidgetId::Setting(row.key),
                        RectF::new(f.rows.x, y, f.rows.w, h),
                        WidgetKind::ArrowRow {
                            label: row.label.to_owned(),
                            value: row.value.clone(),
                            note: row.note.clone(),
                            enabled: row.editable,
                            line: matches!(entries.get(k + 1), Some(Entry::Row(_))),
                            changed: self.sheet.is_changed(i),
                            selected: i == selected,
                        },
                    ));
                }
            }
            y += h;
        }
        let total: f32 = heights.iter().sum();
        if total > f.rows.h + 0.01 {
            let before: f32 = heights[..first].iter().sum();
            out.push(Widget::new(
                WidgetId::Gfx(GfxPart::ScrollBar),
                f.bar,
                WidgetKind::ScrollBar {
                    start: before / total,
                    share: f.rows.h / total,
                },
            ));
        }

        // The selected row's description, Reset, the message, Cancel, Save.
        let mut lines = vec![(APPLIES.to_owned(), Tone::Muted)];
        if let Some(var) = setting.env {
            lines.push((format!("{var} wins over the file"), Tone::Muted));
        }
        out.push(Widget::new(
            WidgetId::Gfx(GfxPart::About),
            f.about,
            WidgetKind::About {
                title: setting.label.to_owned(),
                text: setting.about.to_owned(),
                lines,
            },
        ));
        let button = |id: ButtonId, rect| {
            Widget::new(
                WidgetId::Button(id),
                rect,
                WidgetKind::Button {
                    label: id.label().to_owned(),
                },
            )
        };
        out.push(button(reset, f.reset));
        let n = self.sheet.changes();
        let message = self.sheet.message.clone().or_else(|| {
            if self.sheet.missing() {
                Some((NO_SETTINGS_FILE.to_owned(), Tone::Warn))
            } else if n > 0 {
                let plural = if n == 1 { "" } else { "s" };
                Some((format!("{n} change{plural} not saved yet"), Tone::Muted))
            } else {
                None
            }
        });
        if let Some((text, tone)) = message {
            out.push(Widget::new(
                WidgetId::Message,
                f.message,
                WidgetKind::Text {
                    text,
                    style: TextStyle::Wrapped(tone),
                },
            ));
        }
        out.push(button(ButtonId::GfxCancel, f.cancel));
        out.push(button(ButtonId::GfxSave, f.save));

        let focused = self.focus_visible.then(|| self.focused()).flatten();
        let amount = |list: &[(WidgetId, f32)], id: WidgetId| {
            list.iter()
                .find(|(w, _)| *w == id)
                .map_or(0.0, |&(_, amount)| amount)
        };
        for w in &mut out {
            w.focused = focused == Some(w.id);
            w.hover = amount(&self.hover, w.id);
            w.press = amount(&self.pressed, w.id);
        }
        out
    }
}

/// Device pixels per reference unit for the window (`pages::unit_for`, with
/// its own reference and smallest size).
pub fn unit(client: RectF, dpi: f32) -> f32 {
    unit_for(
        client,
        dpi,
        (GFX_WIDTH, GFX_HEIGHT),
        (GFX_MIN_WIDTH, GFX_MIN_HEIGHT),
    )
}

/// A row's height: one line, or with its note under it (`pages`' rows).
fn row_height(note: bool, u: f32) -> f32 {
    u * (t::ROW_H + if note { t::NOTE_EXTRA } else { 0.0 })
}

/// The last entry the list may start at: from it on, every entry fits.
fn last_first(heights: &[f32], view: f32) -> usize {
    let mut first = heights.len();
    let mut used = 0.0;
    while first > 0 && used + heights[first - 1] <= view + 0.01 {
        first -= 1;
        used += heights[first];
    }
    first.min(heights.len().saturating_sub(1))
}

/// Where the window's parts go.
struct Frame {
    title: RectF,
    subtitle: RectF,
    /// The list's box, and inside it the rows' area and the scroll bar.
    list: RectF,
    rows: RectF,
    bar: RectF,
    about: RectF,
    reset: RectF,
    message: RectF,
    cancel: RectF,
    save: RectF,
}

/// The reference's arrangement: the title, its line and the list on the
/// left (1.1); the description, Reset, the message and Cancel and Save at
/// the foot on the right (0.9).
fn frame(client: RectF, u: f32, reset_id: ButtonId) -> Frame {
    let (pad_x, pad_y) = (client.w * t::GFX_PAD_X, client.h * t::GFX_PAD_Y);
    let inner = RectF::new(
        client.x + pad_x,
        client.y + pad_y,
        (client.w - 2.0 * pad_x).max(0.0),
        (client.h - 2.0 * pad_y).max(0.0),
    );
    let gap = client.w * t::GFX_SIDE_GAP;
    let left_w =
        ((inner.w - gap) * t::GFX_LIST_FLEX / (t::GFX_LIST_FLEX + t::GFX_ABOUT_FLEX)).max(0.0);
    let right_x = inner.x + left_w + gap;
    let right_w = (inner.right() - right_x).max(0.0);

    let title = RectF::new(inner.x, inner.y, left_w, t::GFX_TITLE_H * u);
    let subtitle = RectF::new(inner.x, title.bottom(), left_w, t::GFX_SUBTITLE_H * u);
    let list_y = subtitle.bottom() + t::GFX_SUBTITLE_GAP * u;
    let list = RectF::new(inner.x, list_y, left_w, (inner.bottom() - list_y).max(0.0));
    let side = (t::CARD_PAD_X - t::ROW_INSET) * u;
    let bar_w = t::SCROLL_W * u;
    let pad = t::GFX_LIST_PAD_Y * u;
    let rows = RectF::new(
        list.x + side,
        list.y + pad,
        (list.w - 2.0 * side - bar_w - t::SCROLL_GAP * u).max(0.0),
        (list.h - 2.0 * pad).max(0.0),
    );
    let bar = RectF::new(list.right() - side - bar_w, rows.y, bar_w, rows.h);

    let button_h = t::GFX_BUTTON_H * u;
    let foot = inner.bottom() - button_h;
    let save_w = (ButtonId::GfxSave.width() * u).min(right_w);
    let save = RectF::new(inner.right() - save_w, foot, save_w, button_h);
    let cancel_w = (ButtonId::GfxCancel.width() * u).min(right_w);
    let cancel = RectF::new(
        (save.x - t::CHIP_GAP * u - cancel_w).max(right_x),
        foot,
        cancel_w,
        button_h,
    );
    let message_h = t::GFX_MESSAGE_H * u;
    let message = RectF::new(
        right_x,
        foot - t::MESSAGE_GAP * u - message_h,
        right_w,
        message_h,
    );
    let gap_y = t::CHIP_GAP * u;
    let about_h = (t::ABOUT_MAX_H * u)
        .min(message.y - gap_y - button_h - gap_y - list.y)
        .max(0.0);
    let about = RectF::new(right_x, list.y, right_w, about_h);
    let reset = RectF::new(
        right_x,
        about.bottom() + gap_y,
        (reset_id.width() * u).min(right_w),
        button_h,
    );
    Frame {
        title,
        subtitle,
        list,
        rows,
        bar,
        about,
        reset,
        message,
        cancel,
        save,
    }
}

// ── The window ─────────────────────────────────────────────────────────────

const CLASS: &str = "DarpGraphicsSettings";
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_THICKFRAME.0);
/// A dialog's frame: no icon in the title bar.
const EX_STYLE: WINDOW_EX_STYLE = WS_EX_DLGMODALFRAME;
/// The controller poll timer, and the hover and press fades'.
const PAD_TIMER: usize = 1;
const FADE_TIMER: usize = 2;
/// Painted when Direct2D cannot draw (`#0D0918`, as the launcher's).
const BG_DARK: COLORREF = COLORREF(0x0018_090D);
/// Entries the mouse wheel scrolls per notch.
const WHEEL_ENTRIES: i32 = 3;

/// The window's state, on the window's thread. Never kept borrowed across a
/// call that can send a window a message.
struct Gfx {
    hwnd: Option<HWND>,
    owner: HWND,
    /// Without one the window is not opened ([`open`] says why).
    renderer: Renderer,
    model: GfxModel,
    dpi: u32,
    hover: Hover,
    press: Hover,
    fade_tick: Option<Instant>,
    /// The widget the left button went down on.
    pressed: Option<WidgetId>,
    tracking_mouse: bool,
    pad: Pad,
    /// `PAD_TIMER` runs: the window is in front and no game runs.
    pad_polling: bool,
    /// A Darp game runs (`procs::runtime_running`, looked at when the
    /// window is activated): the controller is not read.
    game_running: bool,
    epoch: Instant,
    /// A key or the controller was the last input.
    by_keys: bool,
}

thread_local! {
    static GFX: RefCell<Option<Gfx>> = const { RefCell::new(None) };
}

/// Runs `f` on the window's state unless it is missing or already borrowed.
fn with_gfx<R>(f: impl FnOnce(&mut Gfx) -> R) -> Option<R> {
    GFX.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Opens the window over `owner` for `<data_dir>\7952987A\settings.ini`,
/// and disables `owner` until it closes. When it closes, `owner` is enabled
/// again before it goes, then gets [`WM_SETTINGS_CLOSED`]; after a save,
/// [`WM_SETTINGS_SAVED`]. Already open: brought to the front.
pub fn open(owner: HWND, data_dir: &Path) -> Result<(), String> {
    if let Some(Some(hwnd)) = with_gfx(|g| g.hwnd) {
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        return Ok(());
    }
    let path = data_dir.join("7952987A").join("settings.ini");
    // No blank window: without Direct2D the window is not opened, and the
    // launcher says so.
    let renderer = Renderer::plain()
        .map_err(|e| format!("Could not open the graphics settings window: {e}"))?;
    let sheet = Sheet::open(path, Box::new(|name| std::env::var(name).ok()));
    let dpi = unsafe { GetDpiForWindow(owner) }.max(96);
    let state = Gfx {
        hwnd: None,
        owner,
        renderer,
        model: GfxModel::new(sheet),
        dpi,
        hover: Hover::default(),
        press: Hover::default(),
        fade_tick: None,
        pressed: None,
        tracking_mouse: false,
        pad: Pad::default(),
        pad_polling: false,
        game_running: false,
        epoch: Instant::now(),
        by_keys: false,
    };
    GFX.with(|cell| *cell.borrow_mut() = Some(state));

    let class = to_wide(CLASS);
    let hwnd = unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let hinst = HINSTANCE(inst.0);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: PCWSTR(class.as_ptr()),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            // No background brush: Direct2D paints every pixel.
            ..Default::default()
        };
        // Registered once; a second registration fails and changes nothing.
        RegisterClassExW(&wc);
        // Centred over the owner, at the owner's DPI; sized again for its
        // own monitor below.
        let size = window_rect(GFX_WIDTH, GFX_HEIGHT, dpi);
        let (w, h) = (size.right - size.left, size.bottom - size.top);
        let mut over = RECT::default();
        let _ = GetWindowRect(owner, &mut over);
        let x = over.left + (over.right - over.left - w) / 2;
        let y = over.top + (over.bottom - over.top - h) / 2;
        CreateWindowExW(
            EX_STYLE,
            PCWSTR(class.as_ptr()),
            w!("Darp graphics settings"),
            STYLE,
            x,
            y.max(over.top),
            w,
            h,
            Some(owner),
            None,
            Some(hinst),
            None,
        )
    };
    let hwnd = match hwnd {
        Ok(hwnd) => hwnd,
        Err(e) => {
            GFX.with(|cell| *cell.borrow_mut() = None);
            return Err(format!("Could not open the graphics settings window: {e}"));
        }
    };
    let window_dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    with_gfx(|g| {
        g.hwnd = Some(hwnd);
        g.dpi = window_dpi;
    });
    unsafe {
        if window_dpi != dpi {
            let size = window_rect(GFX_WIDTH, GFX_HEIGHT, window_dpi);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                size.right - size.left,
                size.bottom - size.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        // The classic modal order: the owner is disabled, then this one
        // is shown and takes the activation.
        let _ = EnableWindow(owner, false);
        let _ = ShowWindow(hwnd, SW_SHOW);
    }
    Ok(())
}

/// Closes the window, dropping the changes held: the owner is enabled
/// first, so the activation goes back to it, then this window goes and
/// the owner is told.
fn close(hwnd: HWND) {
    let Some((owner, by_keys)) = with_gfx(|g| {
        g.model.sheet.cancel();
        (g.owner, g.by_keys)
    }) else {
        return;
    };
    unsafe {
        let _ = EnableWindow(owner, true);
        let _ = DestroyWindow(hwnd);
        let _ = PostMessageW(
            Some(owner),
            WM_SETTINGS_CLOSED,
            WPARAM(usize::from(by_keys)),
            LPARAM(0),
        );
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The window size for a client area of `width`×`height` DIPs at `dpi`.
fn window_rect(width: i32, height: i32, dpi: u32) -> RECT {
    let scale = |v: i32| (v as i64 * dpi as i64 / 96) as i32;
    let mut bounds = RECT {
        left: 0,
        top: 0,
        right: scale(width),
        bottom: scale(height),
    };
    let _ = unsafe { AdjustWindowRectExForDpi(&mut bounds, STYLE, false, EX_STYLE, dpi) };
    bounds
}

/// The client area in device pixels.
fn client_rect(hwnd: HWND) -> RectF {
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    RectF::new(
        0.0,
        0.0,
        (rc.right - rc.left).max(0) as f32,
        (rc.bottom - rc.top).max(0) as f32,
    )
}

fn repaint(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

/// Does `command`; a save tells the owner, a close closes.
fn perform(hwnd: HWND, command: Command) {
    if command == Command::Close {
        close(hwnd);
        return;
    }
    let after = with_gfx(|g| {
        // `procs::guard` reads the process list; it sends no message.
        let after = g.model.run(command, procs::guard);
        g.model.follow(client_rect(hwnd), g.dpi as f32);
        (after, g.owner)
    });
    if let Some((After::Saved, owner)) = after {
        unsafe {
            let _ = PostMessageW(Some(owner), WM_SETTINGS_SAVED, WPARAM(0), LPARAM(0));
        }
    }
    repaint(hwnd);
}

/// A step from a key or the controller. While the ring is hidden, a key
/// that would move or press only shows where the focus is (as in the
/// launcher's window); Back and Tab act at once.
fn navigate(hwnd: HWND, nav: Nav) {
    let command = with_gfx(|g| {
        g.by_keys = true;
        let reveal_only =
            !g.model.focus_visible && !matches!(nav, Nav::Back | Nav::NextTab | Nav::PrevTab);
        g.model.focus_visible = true;
        let command = if reveal_only {
            Command::None
        } else {
            g.model.apply(nav)
        };
        g.model.follow(client_rect(hwnd), g.dpi as f32);
        command
    });
    if let Some(command) = command {
        perform(hwnd, command);
    }
    repaint(hwnd);
}

/// The interactive widget at client point (`x`, `y`).
fn widget_at(hwnd: HWND, g: &Gfx, x: f32, y: f32) -> Option<Widget> {
    g.model
        .layout(client_rect(hwnd), g.dpi as f32)
        .into_iter()
        .rev()
        .find(|w| w.interactive() && w.rect.contains_point(x, y))
}

/// A click on `widget` at `x`: a row is selected, and stepped when the
/// click is on its value (the side says which way); a button is pressed.
fn click(hwnd: HWND, widget: &Widget, x: f32) {
    let command = with_gfx(|g| {
        g.by_keys = false;
        g.model.focus_visible = false;
        match (widget.id, &widget.kind) {
            (WidgetId::Setting(key), WidgetKind::ArrowRow { enabled, .. }) => {
                let i = g.model.sheet.index_of(key)?;
                g.model.select(i);
                let u = unit(client_rect(hwnd), g.dpi as f32);
                let on_value =
                    arrow_value_rect(widget.rect, u).contains_point(x, widget.rect.y + 1.0);
                (*enabled && on_value).then(|| Command::Step(i, arrow_step_at(widget.rect, u, x)))
            }
            (WidgetId::Button(id), _) => {
                let (spot, command) = match id {
                    ButtonId::ResetGame | ButtonId::ResetDarp => (Spot::Reset, Command::Reset),
                    ButtonId::GfxCancel => (Spot::Cancel, Command::Close),
                    ButtonId::GfxSave => (Spot::Save, Command::Save),
                    _ => return None,
                };
                g.model.focus = spot;
                Some(command)
            }
            _ => None,
        }
    })
    .flatten();
    perform(hwnd, command.unwrap_or(Command::None));
}

/// Moves the hover and press fades on by the time since the last tick.
/// `true` while one fades.
fn advance_fades(g: &mut Gfx) -> bool {
    let now = Instant::now();
    let elapsed = g
        .fade_tick
        .map_or(0.0, |t| now.duration_since(t).as_secs_f32() * 1000.0);
    let hover = g.hover.advance(elapsed);
    let press = g.press.advance(elapsed);
    g.model.hover = g.hover.amounts();
    g.model.pressed = g.press.amounts();
    let fading = hover || press;
    g.fade_tick = fading.then_some(now);
    fading
}

/// The mouse is over `id` (`hover`) or the left button is down on it
/// (`press`): its look fades in and the old one out. Repaints only when
/// that changed.
fn set_fade(hwnd: HWND, id: Option<WidgetId>, press: bool) {
    let changed = with_gfx(|g| {
        let target = if press { &mut g.press } else { &mut g.hover };
        if !target.set(id) {
            return None;
        }
        let running = g.fade_tick.is_some();
        Some(advance_fades(g) && !running)
    })
    .flatten();
    if let Some(start) = changed {
        if start {
            unsafe { SetTimer(Some(hwnd), FADE_TIMER, POLL_MS, None) };
        }
        repaint(hwnd);
    }
}

/// Reads the controller only while `active` (in front, not minimised) and
/// no game runs; otherwise its timer is killed.
fn update_pad_polling(hwnd: HWND, active: bool) {
    let change = with_gfx(|g| {
        let want = active && !g.game_running;
        if want == g.pad_polling {
            return None;
        }
        g.pad_polling = want;
        if want {
            g.pad.reset();
        }
        Some(want)
    })
    .flatten();
    unsafe {
        match change {
            Some(true) => {
                SetTimer(Some(hwnd), PAD_TIMER, POLL_MS, None);
            }
            Some(false) => {
                let _ = KillTimer(Some(hwnd), PAD_TIMER);
            }
            None => {}
        }
    }
}

/// The mouse position of a mouse message.
fn mouse_point(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16;
    (f32::from(x), f32::from(y))
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            dress_title_bar(hwnd);
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let dpi =
                with_gfx(|g| g.dpi).unwrap_or_else(|| unsafe { GetDpiForWindow(hwnd) }.max(96));
            let bounds = window_rect(GFX_MIN_WIDTH, GFX_MIN_HEIGHT, dpi);
            let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            info.ptMinTrackSize.x = bounds.right - bounds.left;
            info.ptMinTrackSize.y = bounds.bottom - bounds.top;
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xFFFF) as u32;
            with_gfx(|g| g.dpi = dpi.max(96));
            // Windows' suggested rectangle keeps its place and size in DIPs.
            let r = unsafe { &*(lparam.0 as *const RECT) };
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            repaint(hwnd);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE if wparam.0 as u32 != SIZE_MINIMIZED => {
            let (width, height) = (
                (lparam.0 & 0xFFFF) as u32,
                ((lparam.0 >> 16) & 0xFFFF) as u32,
            );
            with_gfx(|g| {
                g.renderer.resize(width, height);
                g.model.follow(client_rect(hwnd), g.dpi as f32);
            });
            repaint(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let painted = with_gfx(|g| {
                let dpi = g.dpi as f32;
                let model = &g.model;
                g.renderer.paint_widgets(hwnd, |client| {
                    (unit(client, dpi), model.layout(client, dpi))
                })
            });
            if matches!(painted, None | Some(Painted::NotDrawn)) {
                // Direct2D could not draw this time: at least the
                // background colour, not garbage.
                unsafe {
                    let brush = CreateSolidBrush(BG_DARK);
                    let mut client = RECT::default();
                    let _ = GetClientRect(hwnd, &mut client);
                    FillRect(hdc, &client, brush);
                    let _ = DeleteObject(brush.into());
                }
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            if painted == Some(Painted::Again) {
                repaint(hwnd);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let activated = (wparam.0 & 0xFFFF) != 0;
            let active = activated && (wparam.0 >> 16) & 0xFFFF == 0;
            if activated {
                // A game may have started or stopped, and the F10 menu may
                // have changed the file while nothing is held here.
                let running = procs::runtime_running();
                with_gfx(|g| {
                    g.game_running = running;
                    g.model.sheet.reload_if_unchanged();
                });
                repaint(hwnd);
            }
            update_pad_polling(hwnd, active);
            // Gives the window the keyboard focus when it is activated.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let repeat = lparam.0 & (1 << 30) != 0;
            if vk == VK_NEXT.0 || vk == VK_PRIOR.0 {
                let dir = if vk == VK_NEXT.0 { 1 } else { -1 };
                with_gfx(|g| {
                    g.by_keys = true;
                    g.model.focus_visible = true;
                    g.model.page(dir, client_rect(hwnd), g.dpi as f32);
                });
                repaint(hwnd);
                return LRESULT(0);
            }
            let shift = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
            match key_to_nav(vk, shift) {
                Some(nav) => {
                    // A held arrow walks on; Enter, Esc and Tab act once.
                    if !repeat || matches!(nav, Nav::Up | Nav::Down | Nav::Left | Nav::Right) {
                        navigate(hwnd, nav);
                    }
                    LRESULT(0)
                }
                None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_point(lparam);
            let track = with_gfx(|g| !std::mem::replace(&mut g.tracking_mouse, true));
            if track == Some(true) {
                let mut leave = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                if unsafe { TrackMouseEvent(&mut leave) }.is_err() {
                    with_gfx(|g| g.tracking_mouse = false);
                }
            }
            if let Some(hit) = with_gfx(|g| widget_at(hwnd, g, x, y).map(|w| w.id)) {
                set_fade(hwnd, hit, false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_gfx(|g| g.tracking_mouse = false);
            set_fade(hwnd, None, false);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = i32::from(((wparam.0 >> 16) & 0xFFFF) as u16 as i16);
            with_gfx(|g| {
                g.model.wheel(
                    -delta * WHEEL_ENTRIES / 120,
                    client_rect(hwnd),
                    g.dpi as f32,
                );
            });
            repaint(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_point(lparam);
            let hit = with_gfx(|g| {
                g.pressed = widget_at(hwnd, g, x, y).map(|w| w.id);
                g.pressed
            })
            .flatten();
            if hit.is_some() {
                unsafe { SetCapture(hwnd) };
                set_fade(hwnd, hit, true);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_point(lparam);
            let (pressed, hit) =
                with_gfx(|g| (g.pressed.take(), widget_at(hwnd, g, x, y))).unwrap_or((None, None));
            if pressed.is_some() {
                // Sends WM_CAPTURECHANGED, so not inside `with_gfx`.
                let _ = unsafe { ReleaseCapture() };
            }
            set_fade(hwnd, None, true);
            if let Some(widget) = hit
                && pressed == Some(widget.id)
            {
                click(hwnd, &widget, x);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with_gfx(|g| g.pressed = None);
            set_fade(hwnd, None, true);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == PAD_TIMER => {
            let in_front = unsafe { GetForegroundWindow() == hwnd && !IsIconic(hwnd).as_bool() };
            update_pad_polling(hwnd, in_front);
            let navs = with_gfx(|g| {
                if !g.pad_polling {
                    return Vec::new();
                }
                let now = u64::try_from(g.epoch.elapsed().as_millis()).unwrap_or(u64::MAX);
                g.pad.poll(now)
            })
            .unwrap_or_default();
            for nav in navs {
                navigate(hwnd, nav);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == FADE_TIMER => {
            let fading = with_gfx(advance_fades).unwrap_or(false);
            if !fading {
                let _ = unsafe { KillTimer(Some(hwnd), FADE_TIMER) };
            }
            repaint(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            // The title bar's close and Alt+F4: as Cancel.
            close(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = KillTimer(Some(hwnd), PAD_TIMER);
                let _ = KillTimer(Some(hwnd), FADE_TIMER);
            }
            // Destroyed some other way than `close` (its owner went): the
            // owner is never left disabled.
            if let Some(owner) = with_gfx(|g| g.owner) {
                unsafe {
                    let _ = EnableWindow(owner, true);
                }
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            GFX.with(|cell| {
                if let Ok(mut state) = cell.try_borrow_mut() {
                    *state = None;
                }
            });
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::fs;
    use std::path::Path;

    use crate::settings_table::{SETTINGS, TargetKind, find};
    use crate::ui::content::NO_SETTINGS_FILE;
    use crate::ui::text::{Font, Style, Text};
    use crate::ui::widgets::{GfxPart, TextStyle, WidgetKind};

    fn scratch(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("darp-launcher-gfx-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn no_env() -> Env {
        Box::new(|_| None)
    }

    /// A hand-edited file: an ANSI comment, CRLF, an inline comment, a
    /// blank line, both sections.
    const FILE: &[u8] = b"; r\xE9glages\r\n[picture]\r\nresolution = 1440p\r\nframe_rate = 60 ; my cap\r\nhdr = on\r\n\r\n[untested]\r\nwater_quality = medium\r\ntaa = 1\r\n";

    fn sheet_in(dir: &Path, env: Env) -> (PathBuf, Sheet) {
        let path = dir.join("settings.ini");
        fs::write(&path, FILE).unwrap();
        let sheet = Sheet::open(path.clone(), env);
        (path, sheet)
    }

    fn index(sheet: &Sheet, key: &str) -> usize {
        (0..sheet.len())
            .find(|&i| sheet.row(i).key == key)
            .unwrap_or_else(|| panic!("no row {key}"))
    }

    /// A guard that counts its calls and refuses from call `refuse_at` on.
    fn counting(calls: &Cell<u32>, refuse_at: u32) -> impl Fn(&str) -> Result<(), String> + '_ {
        move |action| {
            calls.set(calls.get() + 1);
            if calls.get() >= refuse_at {
                Err(format!(
                    "A Darp game is running. {action} is only possible while it is closed."
                ))
            } else {
                Ok(())
            }
        }
    }

    fn find_widget(widgets: &[Widget], id: WidgetId) -> &Widget {
        widgets
            .iter()
            .find(|w| w.id == id)
            .unwrap_or_else(|| panic!("no {id:?}"))
    }

    #[test]
    fn groups_and_order_follow_table() {
        // Picture's options, then the untested ones, each in the table's order.
        let picture: Vec<&str> = SETTINGS
            .iter()
            .filter(|s| s.page == Page::Picture)
            .map(|s| s.key)
            .collect();
        let untested: Vec<&str> = SETTINGS
            .iter()
            .filter(|s| s.page == Page::Untested)
            .map(|s| s.key)
            .collect();
        assert!(!picture.is_empty() && !untested.is_empty());
        let keys: Vec<&str> = ordered().iter().map(|s| s.key).collect();
        assert_eq!(keys, [picture.clone(), untested.clone()].concat());
        assert_eq!(GROUPS[0].1, "Picture");
        assert_eq!(GROUPS[1].1, "Untested (effect on this PC not known)");

        let dir = scratch("order");
        let (_, sheet) = sheet_in(&dir, no_env());
        let model = GfxModel::new(sheet);
        assert_eq!(model.sheet.len(), SETTINGS.len());
        // Each group's heading, then its rows.
        let entries = model.entries();
        let mut expected = vec![Entry::Heading(0)];
        expected.extend((0..picture.len()).map(Entry::Row));
        expected.push(Entry::Heading(1));
        expected.extend((picture.len()..picture.len() + untested.len()).map(Entry::Row));
        assert_eq!(entries, expected);
        for (i, key) in keys.iter().enumerate() {
            let row = model.sheet.row(i);
            assert_eq!(row.key, *key);
            assert_eq!(row.label, find(key).unwrap().label);
        }

        // The window shows the Picture heading first, its rows under it in
        // order, labelled from the table.
        let client = RectF::new(0.0, 0.0, 900.0, 600.0);
        let widgets = model.layout(client, 96.0);
        let list: Vec<&Widget> = widgets
            .iter()
            .filter(|w| {
                matches!(
                    w.id,
                    WidgetId::Gfx(GfxPart::Heading(_)) | WidgetId::Setting(_)
                )
            })
            .collect();
        assert!(list.len() > 5, "{widgets:#?}");
        assert!(matches!(
            &list[0].kind,
            WidgetKind::Text { text, style: TextStyle::Heading } if text == "Picture"
        ));
        for (w, key) in list[1..].iter().zip(&picture) {
            assert_eq!(w.id, WidgetId::Setting(key));
            assert!(matches!(
                &w.kind,
                WidgetKind::ArrowRow { label, .. } if label == find(key).unwrap().label
            ));
        }
        for pair in list.windows(2) {
            assert!(pair[0].rect.bottom() <= pair[1].rect.y + 0.01, "{pair:?}");
        }
        // Down to the first untested row: its group's heading comes into view
        // above it.
        let mut model = model;
        for _ in 0..picture.len() {
            model.apply(Nav::Down);
            model.follow(client, 96.0);
        }
        assert_eq!(model.selected, picture.len());
        let widgets = model.layout(client, 96.0);
        let heading = find_widget(&widgets, WidgetId::Gfx(GfxPart::Heading(1)));
        let first = find_widget(&widgets, WidgetId::Setting(untested[0]));
        assert!(matches!(
            &heading.kind,
            WidgetKind::Text { text, .. } if text == GROUPS[1].1
        ));
        assert!(heading.rect.bottom() <= first.rect.y + 0.01);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_changes_only_selected_row() {
        let dir = scratch("reset");
        let (path, sheet) = sheet_in(&dir, no_env());
        let mut model = GfxModel::new(sheet);
        let rate = index(&model.sheet, "frame_rate");
        let res = index(&model.sheet, "resolution");
        let water = index(&model.sheet, "water_quality");
        let before: Vec<QuickRow> = (0..model.sheet.len()).map(|i| model.sheet.row(i)).collect();

        // Frame-rate cap 60 -> 120, held.
        model.select(rate);
        assert_eq!(model.apply(Nav::Right), Command::Step(rate, 1));
        assert_eq!(
            model.run(Command::Step(rate, 1), |_: &str| Ok(())),
            After::Stay
        );
        assert_eq!(model.sheet.row(rate).value, "120");
        // Reset on another row: that row only goes to default.
        model.select(water);
        model.focus = Spot::Reset;
        assert_eq!(model.apply(Nav::Activate), Command::Reset);
        model.run(Command::Reset, |_: &str| Ok(()));
        assert_eq!(model.sheet.row(water).value, "default");
        assert_eq!(
            model.sheet.row(rate).value,
            "120",
            "the earlier change stays"
        );
        assert_eq!(model.sheet.changes(), 2);
        for i in (0..model.sheet.len()).filter(|&i| i != rate && i != water) {
            assert_eq!(model.sheet.row(i), before[i], "row {i} unchanged");
        }
        // Nothing is written before Save.
        assert_eq!(fs::read(&path).unwrap(), FILE);

        // Reset says what it sets by the setting's kind.
        assert_eq!(find("water_quality").unwrap().target, TargetKind::Field);
        assert_eq!(
            reset_button(find("water_quality").unwrap()),
            ButtonId::ResetGame
        );
        assert_eq!(ButtonId::ResetGame.label(), "Reset to the game's own value");
        assert_ne!(find("resolution").unwrap().target, TargetKind::Field);
        assert_eq!(
            reset_button(find("resolution").unwrap()),
            ButtonId::ResetDarp
        );
        assert_eq!(ButtonId::ResetDarp.label(), "Reset to Darp's default");
        let client = RectF::new(0.0, 0.0, 900.0, 600.0);
        let widgets = model.layout(client, 96.0);
        find_widget(&widgets, WidgetId::Button(ButtonId::ResetGame));
        model.select(res);
        model.follow(client, 96.0);
        let widgets = model.layout(client, 96.0);
        find_widget(&widgets, WidgetId::Button(ButtonId::ResetDarp));
        assert!(
            widgets
                .iter()
                .all(|w| w.id != WidgetId::Button(ButtonId::ResetGame))
        );

        // A row the environment fixes is not reset, and the window says why.
        let fixed = Sheet::open(
            path.clone(),
            Box::new(|name| (name == "LARP_FRAME_RATE").then(|| "30".to_owned())),
        );
        let mut model = GfxModel::new(fixed);
        model.select(rate);
        model.run(Command::Reset, |_: &str| Ok(()));
        assert_eq!(model.sheet.changes(), 0);
        assert_eq!(model.sheet.row(rate).value, "30");
        assert!(!model.sheet.row(rate).editable);
        let (text, _) = model.sheet.message.clone().expect("a reason");
        assert!(text.contains("LARP_FRAME_RATE"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_discards_edits() {
        let dir = scratch("cancel");
        let (path, sheet) = sheet_in(&dir, no_env());
        let mut model = GfxModel::new(sheet);
        let rate = index(&model.sheet, "frame_rate");
        let hdr = index(&model.sheet, "hdr");
        model.run(Command::Step(rate, 1), |_: &str| Ok(()));
        model.run(Command::Step(hdr, -1), |_: &str| Ok(()));
        assert_eq!(model.sheet.changes(), 2);

        // Esc or B asks to close; Cancel does too.
        assert_eq!(model.apply(Nav::Back), Command::Close);
        model.focus = Spot::Cancel;
        assert_eq!(model.apply(Nav::Activate), Command::Close);
        // Closing drops every change and writes nothing; no guard is asked.
        let calls = Cell::new(0);
        assert_eq!(model.run(Command::Close, counting(&calls, 1)), After::Close);
        assert_eq!(calls.get(), 0);
        assert_eq!(model.sheet.changes(), 0);
        assert_eq!(model.sheet.row(rate).value, "60");
        assert_eq!(model.sheet.row(hdr).value, "on");
        assert_eq!(fs::read(&path).unwrap(), FILE);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_writes_only_edited_keys() {
        let dir = scratch("save");
        let (path, sheet) = sheet_in(&dir, no_env());
        let mut model = GfxModel::new(sheet);
        let rate = index(&model.sheet, "frame_rate");
        let water = index(&model.sheet, "water_quality");
        let hdr = index(&model.sheet, "hdr");
        let ok = |_: &str| Ok(());
        model.run(Command::Step(rate, 1), ok);
        model.run(Command::Step(water, 1), ok);
        // Stepped there and back: not a change.
        model.run(Command::Step(hdr, 1), ok);
        model.run(Command::Step(hdr, -1), ok);
        assert_eq!(model.sheet.changes(), 2);

        // A game runs from the start, or starts between the two asks:
        // nothing is written and the changes are kept.
        for refuse_at in [1, 2] {
            let calls = Cell::new(0);
            assert_eq!(
                model.run(Command::Save, counting(&calls, refuse_at)),
                After::Stay
            );
            assert_eq!(calls.get(), refuse_at);
            assert_eq!(fs::read(&path).unwrap(), FILE);
            assert_eq!(model.sheet.changes(), 2);
            let (text, tone) = model.sheet.message.clone().unwrap();
            assert!(text.contains("Changing settings"), "{text}");
            assert_eq!(tone, Tone::Bad);
        }

        // Saved: only those two lines' bytes change; asked twice.
        let calls = Cell::new(0);
        assert_eq!(model.run(Command::Save, counting(&calls, 99)), After::Saved);
        assert_eq!(calls.get(), 2);
        let expected: &[u8] = b"; r\xE9glages\r\n[picture]\r\nresolution = 1440p\r\nframe_rate = 120 ; my cap\r\nhdr = on\r\n\r\n[untested]\r\nwater_quality = high\r\ntaa = 1\r\n";
        assert_eq!(fs::read(&path).unwrap(), expected);
        // Read again (R12): the rows show the file, nothing is held.
        assert_eq!(model.sheet.changes(), 0);
        assert_eq!(model.sheet.row(rate).value, "120");
        assert_eq!(model.sheet.message.clone().unwrap().1, Tone::Good);

        // Nothing changed: nothing is written.
        assert_eq!(model.run(Command::Save, ok), After::Stay);
        assert_eq!(fs::read(&path).unwrap(), expected);

        // The F10 menu saved since the window read the file (the cap to 30,
        // HDR off): nothing is written over it. The file is read again; a
        // change F10 did not touch stays held, one F10 made too drops out,
        // and the rows not changed here show F10's values.
        model.run(Command::Step(water, 1), ok);
        model.run(Command::Step(hdr, -1), ok);
        assert_eq!(model.sheet.row(hdr).value, "off");
        let held = model.sheet.edits[water].clone().expect("water held");
        let f10: &[u8] = b"; r\xE9glages\r\n[picture]\r\nresolution = 1440p\r\nframe_rate = 30 ; my cap\r\nhdr = off\r\n\r\n[untested]\r\nwater_quality = high\r\ntaa = 1\r\n";
        fs::write(&path, f10).unwrap();
        assert_eq!(model.run(Command::Save, ok), After::Stay);
        assert_eq!(fs::read(&path).unwrap(), f10);
        let (text, tone) = model.sheet.message.clone().unwrap();
        assert!(text.contains("changed on disk"), "{text}");
        assert!(text.contains("1 change is still held"), "{text}");
        assert!(text.contains("press Save again"), "{text}");
        assert_eq!(tone, Tone::Warn);
        assert_eq!(model.sheet.changes(), 1);
        assert!(model.sheet.is_changed(water));
        assert_eq!(model.sheet.edits[water].as_deref(), Some(held.as_str()));
        assert_eq!(model.sheet.row(rate).value, "30");
        assert!(!model.sheet.is_changed(rate));
        assert_eq!(model.sheet.row(hdr).value, "off");
        assert!(!model.sheet.is_changed(hdr));
        // Saved again: over F10's file, only the held line changes.
        assert_eq!(model.run(Command::Save, ok), After::Saved);
        let mut again = f10.to_vec();
        let line: &[u8] = b"water_quality = high";
        let at = again.windows(line.len()).position(|w| w == line).unwrap();
        again.splice(
            at..at + line.len(),
            format!("water_quality = {held}").into_bytes(),
        );
        assert_eq!(fs::read(&path).unwrap(), again);
        assert_eq!(model.sheet.changes(), 0);

        // No settings.ini: every row is shown only, nothing is made.
        let none = dir.join("none.ini");
        let mut model = GfxModel::new(Sheet::open(none.clone(), no_env()));
        model.run(Command::Step(rate, 1), ok);
        assert_eq!(model.sheet.changes(), 0);
        assert!((0..model.sheet.len()).all(|i| !model.sheet.row(i).editable));
        model.run(Command::Save, ok);
        assert!(!none.exists());
        let widgets = model.layout(RectF::new(0.0, 0.0, 900.0, 600.0), 96.0);
        assert!(widgets.iter().any(|w| matches!(
            &w.kind,
            WidgetKind::Text { text, style: TextStyle::Wrapped(Tone::Warn) } if text == NO_SETTINGS_FILE
        )));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_fits_at_min_size_and_150_percent() {
        let dir = scratch("fit");
        let (_, sheet) = sheet_in(
            &dir,
            // Notes on some rows make them taller.
            Box::new(|name| (name == "LARP_UPSCALER").then(|| "turbo".to_owned())),
        );
        let mut model = GfxModel::new(sheet);
        model.sheet.message = Some((
            "A Darp game is running. Changing settings is only possible while it is closed."
                .to_owned(),
            Tone::Bad,
        ));
        let last = model.sheet.len() - 1;
        let text = Text::new().expect("DirectWrite");
        for (w, h, dpi) in [
            (900.0, 600.0, 96.0),
            (700.0, 480.0, 96.0),
            (1050.0, 720.0, 144.0),
            (1350.0, 900.0, 144.0),
            // Smaller than Windows allows at 150 %: the worst case.
            (700.0, 480.0, 144.0),
        ] {
            let client = RectF::new(0.0, 0.0, w, h);
            for selected in [0, last / 2, last] {
                model.select(selected);
                model.focus_visible = true;
                model.follow(client, dpi);
                let widgets = model.layout(client, dpi);
                let list = find_widget(&widgets, WidgetId::Gfx(GfxPart::List)).rect;
                let about = find_widget(&widgets, WidgetId::Gfx(GfxPart::About)).rect;
                for w in &widgets {
                    assert!(client.contains(&w.rect), "{w:#?} outside {client:?}");
                    assert!(w.rect.w > 0.0 && w.rect.h > 0.0, "{w:?} is empty");
                    if matches!(
                        w.id,
                        WidgetId::Setting(_) | WidgetId::Gfx(GfxPart::Heading(_))
                    ) {
                        assert!(list.contains(&w.rect), "{w:?} outside the list");
                    }
                }
                assert!(
                    list.right() <= about.x,
                    "the list is left of the description"
                );
                let interactive: Vec<&Widget> =
                    widgets.iter().filter(|w| w.interactive()).collect();
                for (i, a) in interactive.iter().enumerate() {
                    for b in &interactive[i + 1..] {
                        assert!(!a.rect.overlaps(&b.rect), "{a:?} overlaps {b:?}");
                    }
                }
                // The selected row is shown, highlighted and focused.
                let key = model.sheet.row(selected).key;
                let row = find_widget(&widgets, WidgetId::Setting(key));
                assert!(row.focused);
                assert!(matches!(
                    row.kind,
                    WidgetKind::ArrowRow { selected: true, .. }
                ));
                // Not every row fits: the list scrolls.
                assert!(
                    widgets
                        .iter()
                        .any(|w| matches!(w.kind, WidgetKind::ScrollBar { .. }))
                );
                for id in [ButtonId::GfxCancel, ButtonId::GfxSave] {
                    let b = find_widget(&widgets, WidgetId::Button(id)).rect;
                    assert!(b.x >= about.x - 0.01, "{id:?} on the right side");
                }
                find_widget(&widgets, WidgetId::Gfx(GfxPart::Title));
                find_widget(&widgets, WidgetId::Message);
                // The whole line under the title shows ("Only while the
                // game is closed" too), at every size Windows allows.
                let subtitle = find_widget(&widgets, WidgetId::Gfx(GfxPart::Subtitle));
                assert!(matches!(
                    &subtitle.kind,
                    WidgetKind::Text { text, style: TextStyle::Caption } if text == SUBTITLE
                ));
                assert!(
                    SUBTITLE
                        .to_lowercase()
                        .contains("only while the game is closed")
                );
                let allowed = w >= f32::from(GFX_MIN_WIDTH as u16) * dpi / 96.0;
                if allowed {
                    let u = unit(client, dpi);
                    let need = text.measure(SUBTITLE, Style::new(Font::Body, t::CAPTION_SIZE * u));
                    assert!(
                        need <= subtitle.rect.w,
                        "the subtitle needs {need} of {} at {w}x{h} @{dpi}",
                        subtitle.rect.w
                    );
                }
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
