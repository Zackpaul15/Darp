//! The parts a page is made of, and how each is drawn.
//!
//! [`Widget`] is pure data (a kind, an id and a rectangle in device pixels);
//! `pages::layout_page` makes them and tests them. The `draw` functions at the
//! bottom paint them through [`Painter`].

use super::content::ToolId;
use super::d2d::Painter;
use super::text::{Align, Font, Style};
use super::theme::{self as t, Rgba};
use super::{CardContent, PageId, RectF, Row, Tone};

/// Which widget a widget is: what focus and clicks will refer to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WidgetId {
    /// The left column's backdrop.
    Column,
    Title,
    Version,
    Tab(PageId),
    Notice,
    Play,
    Status,
    LastSession,
    System,
    /// The list of a page other than Play.
    List(PageId),
    /// A small button (a chip in a card, or a page's button).
    Button(ButtonId),
    /// A Game settings ◀ value ▶ row, by its `settings_table` key.
    Setting(&'static str),
    /// A Setup ◀ value ▶ row.
    Choice(SetupChoice),
    /// A Setup row naming a file or folder, with its buttons.
    Path(SetupPath),
    /// A Tools row.
    Tool(ToolId),
    /// The line under the Game settings box.
    Caption,
    /// The page's last message (a result, a refusal).
    Message,
    /// The Clear cache confirmation.
    Confirm,
    /// A part of the All graphics settings window (`gfx_window`).
    Gfx(GfxPart),
}

/// The All graphics settings window's parts that are not rows or buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GfxPart {
    Title,
    Subtitle,
    /// The box the rows scroll in.
    List,
    /// A group's heading in the list (its index in `gfx_window::GROUPS`).
    Heading(usize),
    ScrollBar,
    /// The selected row's description.
    About,
}

/// The Setup page's ◀ ▶ rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SetupChoice {
    Preset,
    Controls,
}

/// The Setup page's file and folder rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SetupPath {
    GameFolder,
    Background,
}

/// What a small button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ButtonId {
    OpenLog,
    ZipLogs,
    /// The Last session card: the logs folder, where the dumps are.
    OpenDumpFolder,
    /// Setup: choose the game folder.
    Browse,
    /// Setup: choose a background picture (R40).
    ChooseBackground,
    /// Setup: back to the built-in picture.
    DefaultBackground,
    /// The Clear cache confirmation's buttons.
    ClearConfirm,
    ClearCancel,
    /// Game settings: opens the All graphics settings window.
    AllSettings,
    /// The All graphics settings window's Reset, for a setting that is a
    /// field of the title's own settings (`TargetKind::Field`): its
    /// `default` is the game's own value...
    ResetGame,
    /// ...and for every other kind: Darp's default.
    ResetDarp,
    /// The All graphics settings window's Cancel and Save.
    GfxCancel,
    GfxSave,
}

impl ButtonId {
    /// Every button, for the test that measures their labels.
    #[cfg(test)]
    pub const ALL: [ButtonId; 13] = [
        ButtonId::OpenLog,
        ButtonId::ZipLogs,
        ButtonId::OpenDumpFolder,
        ButtonId::Browse,
        ButtonId::ChooseBackground,
        ButtonId::DefaultBackground,
        ButtonId::ClearConfirm,
        ButtonId::ClearCancel,
        ButtonId::AllSettings,
        ButtonId::ResetGame,
        ButtonId::ResetDarp,
        ButtonId::GfxCancel,
        ButtonId::GfxSave,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ButtonId::OpenLog => "Open log",
            ButtonId::ZipLogs => "Zip logs",
            ButtonId::OpenDumpFolder => "Open dump folder",
            ButtonId::Browse => "Browse",
            ButtonId::ChooseBackground => "Choose…",
            ButtonId::DefaultBackground => "Use default",
            ButtonId::ClearConfirm => "Clear cache",
            ButtonId::ClearCancel | ButtonId::GfxCancel => "Cancel",
            ButtonId::AllSettings => "All graphics settings…",
            ButtonId::ResetGame => "Reset to the game's own value",
            ButtonId::ResetDarp => "Reset to Darp's default",
            ButtonId::GfxSave => "SAVE",
        }
    }

    /// Its width in units: its label at [`ButtonId::text_size`] and at
    /// least 10 units each side (`chip_labels_fit_their_width` measures
    /// each).
    pub fn width(self) -> f32 {
        match self {
            ButtonId::OpenLog | ButtonId::ZipLogs => t::CHIP_W,
            ButtonId::OpenDumpFolder => 100.0,
            ButtonId::Browse | ButtonId::ClearCancel => 64.0,
            ButtonId::ChooseBackground => 70.0,
            ButtonId::DefaultBackground | ButtonId::ClearConfirm => 84.0,
            ButtonId::AllSettings => 140.0,
            ButtonId::ResetGame => 190.0,
            ButtonId::ResetDarp => 160.0,
            ButtonId::GfxCancel => 80.0,
            ButtonId::GfxSave => 96.0,
        }
    }

    /// Its label's size in units: Save's is larger, the others are chips'.
    pub fn text_size(self) -> f32 {
        if self.primary() {
            t::SAVE_SIZE
        } else {
            t::CHIP_SIZE
        }
    }

    /// Drawn in Play's gradient: the window's Save.
    pub fn primary(self) -> bool {
        self == ButtonId::GfxSave
    }
}

/// The styles of plain text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextStyle {
    /// DARP, in the drawn letters.
    Title,
    Version,
    /// The line under Play.
    Status,
    /// A quiet line under a box.
    Caption,
    /// A page's message, in its tone.
    Message(Tone),
    /// A window's own title in the display face (GRAPHICS SETTINGS).
    WindowTitle,
    /// A group's heading in a list, as a box's title is drawn.
    Heading,
    /// A message on as many lines as its box holds, in its tone.
    Wrapped(Tone),
}

/// A titled glass box listing label/value rows, cut to the rows that fit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InfoList {
    pub title: String,
    pub rows: Vec<Row>,
    /// How many rows, from the first, are shown.
    pub visible: usize,
    /// Not every row fits: the list scrolls instead of growing past its box.
    pub scroll_needed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WidgetKind {
    /// The left column's translucent backdrop.
    Panel,
    Text {
        text: String,
        style: TextStyle,
    },
    Tab {
        page: PageId,
        selected: bool,
    },
    /// The amber test-switch notice.
    Notice {
        text: String,
    },
    PlayButton {
        enabled: bool,
    },
    /// A glass box with a title and lines (Last session). Its buttons are
    /// [`WidgetKind::Button`]s of their own, laid out inside it.
    Card(CardContent),
    InfoList(InfoList),
    /// A small rounded button (`ButtonId::width` wide).
    Button {
        label: String,
    },
    /// A glass box with its title; its rows are widgets of their own.
    Glass {
        title: String,
    },
    /// A setting changed with ◀ ▶ (Left/Right step it rather than moving
    /// the focus). Not `enabled`: shown only, a step does nothing. A `note`
    /// is a line under it, in its tone.
    ArrowRow {
        label: String,
        value: String,
        note: Option<(String, Tone)>,
        enabled: bool,
        /// A hairline under it (not the box's last row).
        line: bool,
        /// Changed and not saved yet: the value is drawn in the accent.
        changed: bool,
        /// The selected row of a list whose description is shown: always
        /// highlighted, whatever the mouse and the focus do.
        selected: bool,
    },
    /// A thin bar at a list's right: where the rows shown are among all of
    /// them (shares of the whole, 0..=1).
    ScrollBar {
        start: f32,
        share: f32,
    },
    /// A glass box describing one setting: its title, its description on as
    /// many lines as it needs, then `lines` under it.
    About {
        title: String,
        text: String,
        lines: Vec<(String, Tone)>,
    },
    /// A Tools row: icon, label, and its note on the right. `busy`: its
    /// work runs; shown dimmed, a press does nothing.
    ToolRow {
        tool: ToolId,
        label: String,
        note: String,
        busy: bool,
        line: bool,
    },
    /// A Setup row naming a folder or file; its buttons are widgets of
    /// their own at its right.
    PathRow {
        label: String,
        value: String,
        /// Device pixels at its right kept for its buttons.
        reserve: f32,
        line: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Widget {
    pub id: WidgetId,
    /// In device pixels.
    pub rect: RectF,
    pub kind: WidgetKind,
    /// Has the keyboard and controller focus, and the ring is shown
    /// (`Model::focus`).
    pub focused: bool,
    /// How far the mouse-hover highlight has faded in, 0..=1
    /// (`Model::hover`).
    pub hover: f32,
    /// How far the pressed look has faded in, 0..=1 (`Model::pressed`).
    pub press: f32,
}

impl Widget {
    pub fn new(id: WidgetId, rect: RectF, kind: WidgetKind) -> Self {
        Self {
            id,
            rect,
            kind,
            focused: false,
            hover: 0.0,
            press: 0.0,
        }
    }

    /// Takes clicks, keys or the controller: the focus moves between these,
    /// in the order of the widget list.
    pub fn interactive(&self) -> bool {
        matches!(
            self.kind,
            WidgetKind::Tab { .. }
                | WidgetKind::PlayButton { .. }
                | WidgetKind::Button { .. }
                | WidgetKind::ArrowRow { .. }
                | WidgetKind::ToolRow { .. }
        )
    }

    /// Belongs to the left column rather than the page.
    pub fn in_column(&self) -> bool {
        matches!(
            self.id,
            WidgetId::Column | WidgetId::Title | WidgetId::Version | WidgetId::Tab(_)
        )
    }
}

// ── Drawing ────────────────────────────────────────────────────────────────

fn tone_color(tone: Tone) -> Rgba {
    match tone {
        Tone::Body => t::BODY,
        Tone::Muted => t::MUTED,
        Tone::Good => t::GOOD,
        Tone::Warn => t::WARN,
        Tone::Bad => t::BAD,
    }
}

/// The widgets [`draw_backdrop`] paints something for, with their
/// rectangles: the column, the glass boxes (their shadows) and an enabled
/// Play button (its glow). The backdrop is drawn again only when these, the
/// size or the unit change.
pub fn backdrop_parts(widgets: &[Widget]) -> Vec<(WidgetId, RectF)> {
    widgets
        .iter()
        .filter(|w| {
            matches!(
                w.kind,
                WidgetKind::Panel
                    | WidgetKind::Card(_)
                    | WidgetKind::InfoList(_)
                    | WidgetKind::Glass { .. }
                    | WidgetKind::About { .. }
                    | WidgetKind::PlayButton { enabled: true }
            )
        })
        .map(|w| (w.id, w.rect))
        .collect()
}

/// What lies under the widgets and changes only with the layout: the column
/// backdrop, the glass boxes' soft shadows and Play's glow (DARP has no glow;
/// its letters carry their own outline and shadow).
pub fn draw_backdrop(p: &Painter, widgets: &[Widget]) {
    let u = p.u;
    for w in widgets.iter().filter(|w| w.kind == WidgetKind::Panel) {
        draw_panel(p, w.rect);
    }
    let glass: Vec<RectF> = widgets
        .iter()
        .filter(|w| {
            matches!(
                w.kind,
                WidgetKind::Card(_)
                    | WidgetKind::InfoList(_)
                    | WidgetKind::Glass { .. }
                    | WidgetKind::About { .. }
            )
        })
        .map(|w| w.rect)
        .collect();
    if !glass.is_empty() {
        let shadow = [(t::GLASS_SHADOW_SIGMA * u, t::GLASS_SHADOW)];
        p.glow(&shadow, t::GLASS_SHADOW_DROP * u, |q| {
            for r in &glass {
                q.fill_round(*r, t::GLASS_RADIUS * u, t::rgb(0));
            }
        });
    }
    for w in widgets {
        if w.kind == (WidgetKind::PlayButton { enabled: true }) {
            let passes = [t::PLAY_GLOW_NEAR, t::PLAY_GLOW_FAR].map(|(s, c)| (s * u, c));
            p.glow(&passes, 0.0, |q| {
                q.fill_round(w.rect, t::GLASS_RADIUS * u, t::BODY);
            });
        }
    }
}

/// Paints every widget, over what [`draw_backdrop`] drew, then the focus
/// ring. Hover and focus are drawn here, each paint, never into the backdrop.
pub fn draw_all(p: &Painter, widgets: &[Widget]) {
    for w in widgets {
        draw(p, w);
    }
    for w in widgets.iter().filter(|w| w.focused) {
        draw_focus_ring(p, w);
    }
}

/// An accent ring just outside the focused widget, following its corners.
fn draw_focus_ring(p: &Painter, w: &Widget) {
    let u = p.u;
    let radius = corner_radius(w, u);
    let gap = t::FOCUS_GAP * u;
    p.stroke_round(
        w.rect.inset(-gap),
        radius + gap,
        t::ACCENT,
        t::FOCUS_WIDTH * p.px,
    );
}

/// The radius of `w`'s corners, for its focus ring and pressed look.
fn corner_radius(w: &Widget, u: f32) -> f32 {
    match w.kind {
        WidgetKind::Tab { .. } => t::TAB_RADIUS * u,
        WidgetKind::Button { .. } => w.rect.h / 2.0,
        WidgetKind::ArrowRow { .. } | WidgetKind::ToolRow { .. } => t::ROW_RADIUS * u,
        _ => t::GLASS_RADIUS * u,
    }
}

fn draw(p: &Painter, w: &Widget) {
    draw_kind(p, w);
    // The pressed look, over the widget, fading as hover does; not on what
    // a press does nothing to.
    let usable = match w.kind {
        WidgetKind::ArrowRow { enabled, .. } | WidgetKind::PlayButton { enabled } => enabled,
        WidgetKind::ToolRow { busy, .. } => !busy,
        _ => w.interactive(),
    };
    if w.press > 0.0 && usable {
        p.fill_round(w.rect, corner_radius(w, p.u), t::PRESS_SHADE.fade(w.press));
    }
}

fn draw_kind(p: &Painter, w: &Widget) {
    let u = p.u;
    let r = w.rect;
    match &w.kind {
        WidgetKind::Panel => {}
        WidgetKind::Text { text, style } => match style {
            TextStyle::Title => draw_title(p, r, text),
            TextStyle::Version => p.text_shadowed(
                text,
                r,
                Style::new(Font::Body, t::VERSION_SIZE * u),
                t::MUTED,
                t::TEXT_SHADOW,
            ),
            TextStyle::Status => p.text_shadowed(
                text,
                r,
                Style::new(Font::Body, t::STATUS_SIZE * u).align(Align::Center),
                t::BODY,
                t::TEXT_SHADOW,
            ),
            TextStyle::Caption => p.text_shadowed(
                text,
                r,
                Style::new(Font::Body, t::CAPTION_SIZE * u),
                t::MUTED,
                t::TEXT_SHADOW,
            ),
            TextStyle::Message(tone) => p.text_shadowed(
                text,
                r,
                Style::new(Font::Body, t::MESSAGE_SIZE * u),
                tone_color(*tone),
                t::TEXT_SHADOW,
            ),
            TextStyle::WindowTitle => p.text_shadowed(
                &text.to_uppercase(),
                r,
                Style::new(Font::Display, t::GFX_TITLE_SIZE * u).spaced(0.04),
                t::BODY,
                t::TEXT_SHADOW,
            ),
            TextStyle::Heading => p.text(
                &text.to_uppercase(),
                r,
                Style::new(Font::Display, t::CARD_TITLE_SIZE * u).spaced(t::CARD_TITLE_SPACING),
                t::MUTED,
            ),
            TextStyle::Wrapped(tone) => {
                p.clip(r);
                p.paragraph(
                    text,
                    r,
                    Style::new(Font::Body, t::MESSAGE_SIZE * u),
                    tone_color(*tone),
                );
                p.unclip();
            }
        },
        WidgetKind::Tab { page, selected } => draw_tab(p, r, *page, *selected, w.hover),
        WidgetKind::Notice { text } => draw_notice(p, r, text),
        WidgetKind::PlayButton { enabled } => draw_play(p, r, *enabled, w.hover),
        WidgetKind::Card(card) => draw_card(p, r, card),
        WidgetKind::InfoList(list) => draw_list(p, r, list),
        WidgetKind::Button { label } => match w.id {
            WidgetId::Button(id) if id.primary() => draw_primary(p, r, label, id, w.hover),
            _ => draw_button(p, r, label, w.hover),
        },
        WidgetKind::Glass { title } => {
            draw_glass(p, r);
            glass_title(p, r, title, Tone::Muted);
        }
        WidgetKind::ArrowRow {
            label,
            value,
            note,
            enabled,
            line,
            changed,
            selected,
        } => draw_arrow_row(
            p,
            w,
            (label, value, note.as_ref()),
            *enabled,
            *line,
            (*changed, *selected),
        ),
        WidgetKind::ScrollBar { start, share } => draw_scroll_bar(p, r, *start, *share),
        WidgetKind::About { title, text, lines } => draw_about(p, r, title, text, lines),
        WidgetKind::ToolRow {
            tool,
            label,
            note,
            busy,
            line,
        } => draw_tool_row(p, w, *tool, label, note, *busy, *line),
        WidgetKind::PathRow {
            label,
            value,
            reserve,
            line,
        } => draw_path_row(p, r, label, value, *reserve, *line),
    }
}

fn draw_panel(p: &Painter, r: RectF) {
    p.fill_rect(r, t::COLUMN_FILL);
    p.fill_rect(RectF::new(r.right() - p.px, r.y, p.px, r.h), t::COLUMN_EDGE);
}

/// DARP in the drawn letters at the left of `r`; in the display face if the
/// letters could not be made.
fn draw_title(p: &Painter, r: RectF, text: &str) {
    if !p.logo(text, r, false, t::LOGO_FILL) {
        p.text(
            text,
            r,
            Style::new(Font::Display, t::TITLE_SIZE * p.u).spaced(0.04),
            t::BODY,
        );
    }
}

fn draw_tab(p: &Painter, r: RectF, page: PageId, selected: bool, hover: f32) {
    let u = p.u;
    if selected {
        p.fill_round(r, t::TAB_RADIUS * u, t::TAB_ON_FILL);
        p.stroke_round(r, t::TAB_RADIUS * u, t::TAB_ON_EDGE, p.px);
        if hover > 0.0 {
            p.fill_round(r, t::TAB_RADIUS * u, t::HOVER_SHEEN.fade(hover));
        }
    } else if hover > 0.0 {
        p.fill_round(
            r,
            t::TAB_RADIUS * u,
            t::TAB_ON_FILL.fade(t::TAB_HOVER * hover),
        );
    }
    let off = t::TAB_OFF_ALPHA + (1.0 - t::TAB_OFF_ALPHA) * hover;
    let ink = t::BODY.fade(if selected { 1.0 } else { off });
    let (pad, icon) = (12.0 * u, 14.0 * u);
    let icon_box = RectF::new(r.x + pad, r.y + (r.h - icon) / 2.0, icon, icon);
    draw_icon(p, page, icon_box, ink);
    let x = icon_box.right() + 10.0 * u;
    p.text(
        page.label(),
        RectF::new(x, r.y, (r.right() - pad - x).max(0.0), r.h),
        Style::new(Font::Display, t::TAB_SIZE * u),
        ink,
    );
}

/// The tabs' line icons: play, gear, list, folder.
fn draw_icon(p: &Painter, page: PageId, b: RectF, c: Rgba) {
    let s = b.w;
    let at = |fx: f32, fy: f32| (b.x + fx * s, b.y + fy * s);
    let width = (s * 0.1).max(p.px);
    match page {
        PageId::Play => p.path(
            &[at(0.2, 0.12), at(0.2, 0.88), at(0.88, 0.5)],
            c,
            true,
            true,
            0.0,
        ),
        PageId::GameSettings => {
            let (cx, cy) = at(0.5, 0.5);
            p.circle((cx, cy), 0.2 * s, c, width);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let (dx, dy) = (a.cos() * s, a.sin() * s);
                p.line(
                    (cx + 0.31 * dx, cy + 0.31 * dy),
                    (cx + 0.46 * dx, cy + 0.46 * dy),
                    c,
                    width * 1.5,
                );
            }
        }
        PageId::Tools => {
            for fy in [0.24, 0.5, 0.76] {
                p.line(at(0.1, fy), at(0.9, fy), c, width);
            }
        }
        PageId::Setup => p.path(
            &[
                at(0.08, 0.2),
                at(0.4, 0.2),
                at(0.5, 0.32),
                at(0.92, 0.32),
                at(0.92, 0.82),
                at(0.08, 0.82),
            ],
            c,
            false,
            true,
            width,
        ),
    }
}

/// The amber pill: a warning sign, the notice's title in the display face
/// and the rest of it in the body face (`split_notice`).
fn draw_notice(p: &Painter, r: RectF, text: &str) {
    let u = p.u;
    let (title, body) = super::split_notice(text);
    let title_style = Style::new(Font::Display, t::NOTICE_TITLE_SIZE * u);
    let body_style = Style::new(Font::Body, t::NOTICE_SIZE * u);
    let (pad, icon, gap) = (10.0 * u, 12.0 * u, 6.0 * u);
    let title_w = p.measure(title, title_style);
    let space = if body.is_empty() { 0.0 } else { 5.0 * u };
    let text_w = title_w + space + p.measure(body, body_style);
    let pill = RectF::new(
        r.x,
        r.y,
        (2.0 * pad + icon + gap + text_w + 1.0).min(r.w),
        r.h,
    );
    p.fill_round(pill, r.h / 2.0, t::NOTICE_FILL);
    p.stroke_round(pill, r.h / 2.0, t::NOTICE_EDGE, p.px);
    let b = RectF::new(pill.x + pad, pill.y + (pill.h - icon) / 2.0, icon, icon);
    let at = |fx: f32, fy: f32| (b.x + fx * icon, b.y + fy * icon);
    let width = (icon * 0.1).max(p.px);
    p.path(
        &[at(0.5, 0.06), at(0.96, 0.9), at(0.04, 0.9)],
        t::WARN,
        false,
        true,
        width,
    );
    p.line(at(0.5, 0.36), at(0.5, 0.62), t::WARN, width);
    p.line(at(0.5, 0.72), at(0.5, 0.78), t::WARN, width);
    let x = b.right() + gap;
    let end = (pill.right() - pad).max(x);
    let title_w = title_w.min(end - x);
    p.text(
        title,
        RectF::new(x, pill.y, title_w + p.px, pill.h),
        title_style,
        t::WARN,
    );
    let x = x + title_w + space;
    p.text(
        body,
        RectF::new(x, pill.y, (end - x).max(0.0), pill.h),
        body_style,
        t::WARN,
    );
}

fn draw_play(p: &Painter, r: RectF, enabled: bool, hover: f32) {
    let radius = t::GLASS_RADIUS * p.u;
    if enabled {
        p.gradient_round(r, radius, t::PLAY_FROM, t::PLAY_TO);
        if hover > 0.0 {
            p.fill_round(r, radius, t::HOVER_SHEEN.fade(hover));
        }
        p.stroke_round(r, radius, t::PLAY_BORDER, p.px);
    } else {
        p.fill_round(r, radius, t::MUTED.fade(0.2));
        p.stroke_round(r, radius, t::MUTED.fade(0.4), p.px);
    }
    // The letters' box, centred in the button; the display face when the
    // letters could not be made.
    let h = (t::PLAY_LETTERS_H * p.u).min(r.h);
    let letters = RectF::new(r.x, r.y + (r.h - h) / 2.0, r.w, h);
    let ink = if enabled { t::LOGO_FILL } else { t::MUTED };
    if !p.logo("PLAY", letters, true, ink) {
        p.text(
            "PLAY",
            r,
            Style::new(Font::Display, t::PLAY_SIZE * p.u)
                .align(Align::Center)
                .spaced(0.04),
            ink,
        );
    }
}

fn draw_glass(p: &Painter, r: RectF) {
    let radius = t::GLASS_RADIUS * p.u;
    p.fill_round(r, radius, t::GLASS_FILL);
    p.stroke_round(r, radius, t::GLASS_BORDER, p.px);
}

/// A glass box's padded inside and its uppercase title.
fn glass_title(p: &Painter, r: RectF, title: &str, tone: Tone) -> RectF {
    let u = p.u;
    let inner = RectF::new(
        r.x + t::CARD_PAD_X * u,
        r.y + t::CARD_PAD_Y * u,
        (r.w - 2.0 * t::CARD_PAD_X * u).max(0.0),
        (r.h - 2.0 * t::CARD_PAD_Y * u).max(0.0),
    );
    p.text(
        &title.to_uppercase(),
        RectF::new(inner.x, inner.y, inner.w, t::CARD_TITLE_H * u),
        Style::new(Font::Display, t::CARD_TITLE_SIZE * u).spaced(t::CARD_TITLE_SPACING),
        tone_color(tone),
    );
    inner
}

fn draw_card(p: &Painter, r: RectF, card: &CardContent) {
    let u = p.u;
    draw_glass(p, r);
    p.clip(r);
    let inner = glass_title(p, r, &card.title, card.title_tone);
    let mut y = inner.y + (t::CARD_TITLE_H + t::CARD_TITLE_GAP) * u;
    let style = Style::new(Font::Body, t::CARD_TEXT_SIZE * u);
    for (line, tone) in &card.lines {
        let h = t::CARD_LINE_H * u;
        if card.wrap {
            // As many rows as it takes; the layout made the card tall
            // enough (`pages::card_rows`).
            let used = p.paragraph(
                line,
                RectF::new(inner.x, y, inner.w, (inner.bottom() - y).max(h)),
                style,
                tone_color(*tone),
            );
            y += used.max(h);
        } else {
            p.text(
                line,
                RectF::new(inner.x, y, inner.w, h),
                style,
                tone_color(*tone),
            );
            y += h;
        }
    }
    p.unclip();
}

/// A small rounded button: a chip with its label in the display face.
fn draw_button(p: &Painter, r: RectF, label: &str, hover: f32) {
    let radius = r.h / 2.0;
    p.fill_round(r, radius, t::CHIP_FILL);
    if hover > 0.0 {
        p.fill_round(r, radius, t::HOVER_SHEEN.fade(hover));
    }
    p.stroke_round(r, radius, t::CHIP_EDGE, p.px);
    p.text(
        label,
        r,
        Style::new(Font::Display, t::CHIP_SIZE * p.u).align(Align::Center),
        t::BODY,
    );
}

/// A row's hover highlight (`.sel.hot` of the reference), when it can be
/// used.
fn row_hover(p: &Painter, w: &Widget, usable: bool) {
    if usable && w.hover > 0.0 {
        p.fill_round(w.rect, t::ROW_RADIUS * p.u, t::ROW_HOT.fade(w.hover));
    }
}

/// The hairline under a row of a box.
fn row_line(p: &Painter, r: RectF) {
    let inset = t::ROW_INSET * p.u;
    p.fill_rect(
        RectF::new(
            r.x + inset,
            r.bottom() - p.px,
            (r.w - 2.0 * inset).max(0.0),
            p.px,
        ),
        t::ROW_LINE,
    );
}

/// A row's label on its left, in the display face; returns where it ends.
fn row_label(p: &Painter, r: RectF, label: &str, max_w: f32) -> f32 {
    let u = p.u;
    let label = label.to_uppercase();
    let style = Style::new(Font::Display, t::ROW_LABEL_SIZE * u).spaced(t::ROW_LABEL_SPACING);
    let x = r.x + t::ROW_INSET * u;
    let w = p.measure(&label, style).min(max_w.max(0.0));
    p.text(
        &label,
        RectF::new(x, r.y, w + p.px, t::ROW_H * u),
        style,
        t::MUTED,
    );
    x + w
}

/// The window's Save: Play's gradient, its label larger in the display face.
fn draw_primary(p: &Painter, r: RectF, label: &str, id: ButtonId, hover: f32) {
    let radius = r.h / 2.0;
    p.gradient_round(r, radius, t::PLAY_FROM, t::PLAY_TO);
    if hover > 0.0 {
        p.fill_round(r, radius, t::HOVER_SHEEN.fade(hover));
    }
    p.stroke_round(r, radius, t::PLAY_BORDER, p.px);
    p.text(
        label,
        r,
        Style::new(Font::Display, id.text_size() * p.u)
            .align(Align::Center)
            .spaced(0.04),
        t::LOGO_FILL,
    );
}

/// A list's scroll bar: a faint track and the thumb over the part shown.
fn draw_scroll_bar(p: &Painter, r: RectF, start: f32, share: f32) {
    let radius = r.w / 2.0;
    p.fill_round(r, radius, t::SCROLL_TRACK);
    let h = (r.h * share.clamp(0.0, 1.0)).max(r.w * 2.0).min(r.h);
    let y = r.y + (r.h - h) * (start / (1.0 - share).max(f32::EPSILON)).clamp(0.0, 1.0);
    p.fill_round(RectF::new(r.x, y, r.w, h), radius, t::SCROLL_THUMB);
}

/// The description box: the setting's name, what it does on as many lines
/// as it needs, then its other lines (when it applies, what wins over it),
/// all cut at the box's foot.
fn draw_about(p: &Painter, r: RectF, title: &str, text: &str, lines: &[(String, Tone)]) {
    let u = p.u;
    draw_glass(p, r);
    p.clip(r);
    let inner = glass_title(p, r, title, Tone::Muted);
    let mut y = inner.y + (t::CARD_TITLE_H + t::CARD_TITLE_GAP) * u;
    let used = p.paragraph(
        text,
        RectF::new(inner.x, y, inner.w, (inner.bottom() - y).max(0.0)),
        Style::new(Font::Body, t::ABOUT_SIZE * u),
        t::BODY,
    );
    y += used + t::ABOUT_GAP * u;
    for (line, tone) in lines {
        let h = t::CARD_LINE_H * u;
        p.text(
            line,
            RectF::new(inner.x, y, inner.w, h),
            Style::new(Font::Body, t::NOTE_SIZE * u),
            tone_color(*tone),
        );
        y += h;
    }
    p.unclip();
}

/// A ◀ value ▶ row: the label on the left, the value between two arrows on
/// the right (`pages::arrow_value_rect`); shown only, without arrows, when
/// not `enabled`; its note on a line under it. A `changed` value is drawn in
/// the accent; a `selected` row is highlighted.
fn draw_arrow_row(
    p: &Painter,
    w: &Widget,
    (label, value, note): (&str, &str, Option<&(String, Tone)>),
    enabled: bool,
    line: bool,
    (changed, selected): (bool, bool),
) {
    let u = p.u;
    let r = w.rect;
    if selected {
        p.fill_round(r, t::ROW_RADIUS * u, t::ROW_HOT);
    }
    row_hover(p, w, enabled && !selected);
    let v = super::pages::arrow_value_rect(r, u);
    row_label(p, r, label, v.x - r.x - 2.0 * t::ROW_INSET * u);
    let value_style = Style::new(Font::Body, t::ROW_VALUE_SIZE * u);
    if enabled {
        let (arrow, cy) = (t::ARROW_SIZE * u, v.y + v.h / 2.0);
        let ink = t::BODY.fade(t::ARROW_ALPHA);
        let (left, right) = (v.x, v.right());
        p.path(
            &[
                (left + arrow, cy - arrow / 2.0),
                (left + arrow, cy + arrow / 2.0),
                (left, cy),
            ],
            ink,
            true,
            true,
            0.0,
        );
        p.path(
            &[
                (right - arrow, cy - arrow / 2.0),
                (right - arrow, cy + arrow / 2.0),
                (right, cy),
            ],
            ink,
            true,
            true,
            0.0,
        );
        let inside = left + arrow + 6.0 * u;
        p.text(
            value,
            RectF::new(
                inside,
                v.y,
                (right - arrow - 6.0 * u - inside).max(0.0),
                v.h,
            ),
            value_style.align(Align::Center),
            if changed { t::ACCENT } else { t::BODY },
        );
    } else {
        p.text(value, v, value_style.align(Align::End), t::MUTED);
    }
    if let Some((text, tone)) = note {
        let x = r.x + t::ROW_INSET * u;
        p.text(
            text,
            RectF::new(
                x,
                r.y + (t::ROW_H - t::NOTE_LIFT) * u,
                (r.right() - t::ROW_INSET * u - x).max(0.0),
                t::NOTE_H * u,
            ),
            Style::new(Font::Body, t::NOTE_SIZE * u),
            tone_color(*tone),
        );
    }
    if line {
        row_line(p, r);
    }
}

/// A Tools row: its icon, its label, and its note at the right; dimmed
/// while its work runs.
fn draw_tool_row(
    p: &Painter,
    w: &Widget,
    tool: ToolId,
    label: &str,
    note: &str,
    busy: bool,
    line: bool,
) {
    let u = p.u;
    let r = w.rect;
    row_hover(p, w, !busy);
    let icon = t::TOOL_ICON_SIZE * u;
    let b = RectF::new(r.x + t::ROW_INSET * u, r.y + (r.h - icon) / 2.0, icon, icon);
    let ink = if busy {
        t::TOOL_ICON.fade(0.5)
    } else {
        t::TOOL_ICON
    };
    draw_tool_icon(p, tool, b, ink);
    let label_style = Style::new(Font::Body, t::TOOL_LABEL_SIZE * u);
    let x = b.right() + 10.0 * u;
    let label_w = p.measure(label, label_style).min((r.w * 0.5).max(0.0));
    p.text(
        label,
        RectF::new(x, r.y, label_w + p.px, r.h),
        label_style,
        if busy { t::MUTED } else { t::BODY },
    );
    let note_x = x + label_w + 14.0 * u;
    p.text(
        note,
        RectF::new(
            note_x,
            r.y,
            (r.right() - t::ROW_INSET * u - note_x).max(0.0),
            r.h,
        ),
        Style::new(Font::Body, t::NOTE_SIZE * u).align(Align::End),
        if busy {
            t::ACCENT
        } else {
            t::BODY.fade(t::TOOL_NOTE_ALPHA)
        },
    );
    if line {
        row_line(p, r);
    }
}

/// The Tools rows' line icons, after the reference's 16-unit drawings.
fn draw_tool_icon(p: &Painter, tool: ToolId, b: RectF, c: Rgba) {
    let s = b.w / 16.0;
    let at = |x: f32, y: f32| (b.x + x * s, b.y + y * s);
    let width = (1.4 * s).max(p.px);
    let open = |points: &[(f32, f32)]| {
        let points: Vec<(f32, f32)> = points.iter().map(|&(x, y)| at(x, y)).collect();
        p.path(&points, c, false, false, width);
    };
    let closed = |points: &[(f32, f32)]| {
        let points: Vec<(f32, f32)> = points.iter().map(|&(x, y)| at(x, y)).collect();
        p.path(&points, c, false, true, width);
    };
    let line = |x1: f32, y1: f32, x2: f32, y2: f32| p.line(at(x1, y1), at(x2, y2), c, width);
    let rect = |x: f32, y: f32, w: f32, h: f32, radius: f32| {
        // `stroke_round` draws inside its rectangle: centre the stroke on
        // the drawing's edge as SVG does.
        let half = 0.7;
        p.stroke_round(
            RectF::new(
                b.x + (x - half) * s,
                b.y + (y - half) * s,
                (w + 2.0 * half) * s,
                (h + 2.0 * half) * s,
            ),
            (radius + half) * s,
            c,
            width,
        );
    };
    let folder = [
        (2.0, 4.5),
        (6.0, 4.5),
        (7.2, 6.0),
        (14.0, 6.0),
        (14.0, 13.0),
        (2.0, 13.0),
    ];
    match tool {
        ToolId::BackUp => {
            line(8.0, 2.0, 8.0, 10.0);
            open(&[(5.0, 7.0), (8.0, 10.0), (11.0, 7.0)]);
            open(&[(2.5, 10.5), (2.5, 13.0), (13.5, 13.0), (13.5, 10.5)]);
        }
        ToolId::ViewSaves => {
            closed(&folder);
            line(6.0, 9.5, 10.0, 9.5);
        }
        ToolId::OpenLogs => closed(&folder),
        ToolId::ZipLogs => {
            rect(2.5, 3.0, 11.0, 10.5, 1.5);
            line(8.0, 3.0, 8.0, 5.0);
            line(8.0, 6.5, 8.0, 8.0);
            line(8.0, 9.5, 8.0, 11.0);
        }
        ToolId::F11Pictures => {
            rect(2.0, 3.5, 12.0, 9.5, 1.5);
            p.circle(at(6.0, 7.0), 1.2 * s, c, width);
            open(&[
                (3.0, 12.0),
                (6.5, 9.0),
                (9.0, 11.0),
                (11.0, 9.5),
                (13.0, 11.5),
            ]);
        }
        ToolId::Fsr => {
            rect(4.0, 4.0, 8.0, 8.0, 1.0);
            for v in [6.0, 10.0] {
                line(v, 1.5, v, 4.0);
                line(v, 12.0, v, 14.5);
                line(1.5, v, 4.0, v);
                line(12.0, v, 14.5, v);
            }
        }
        ToolId::ClearCache => {
            line(3.0, 4.5, 13.0, 4.5);
            open(&[(6.0, 4.5), (6.0, 3.0), (10.0, 3.0), (10.0, 4.5)]);
            open(&[(4.5, 4.5), (5.2, 13.5), (10.8, 13.5), (11.5, 4.5)]);
        }
        ToolId::CheckUpdates => {
            // Most of a circle of radius 5 round (8, 8), clockwise from
            // its right, and an arrow head at its open end.
            let arc: Vec<(f32, f32)> = (0..=21)
                .map(|i| {
                    let a = (i as f32 * 15.0).min(314.0).to_radians();
                    (8.0 + 5.0 * a.cos(), 8.0 + 5.0 * a.sin())
                })
                .collect();
            open(&arc);
            open(&[(13.0, 2.5), (13.0, 5.5), (10.0, 5.5)]);
        }
    }
}

/// A Setup row naming a folder or file: its label on the left, the name
/// right-aligned before the `reserve` pixels its buttons take.
/// `path` as it fits in `max_w` (as `measure` measures text): whole, or cut
/// in the middle with `…` so the start and the last folder's name stay; when
/// even that name is too long, `…` and as much of its end as fits.
pub fn ellipsize_middle(path: &str, max_w: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(path) <= max_w {
        return path.to_owned();
    }
    let chars: Vec<char> = path.chars().collect();
    let is_sep = |c: &char| *c == '\\' || *c == '/';
    // The last name starts at the separator before it; one at the very end
    // (`F:\Games\`) belongs to it.
    let named = chars.len() - chars.iter().rev().take_while(|c| is_sep(c)).count();
    let tail_at = chars[..named].iter().rposition(is_sep).unwrap_or(0);
    let tail: String = chars[tail_at..].iter().collect();
    let joined = |n: usize| format!("{}…{tail}", chars[..n].iter().collect::<String>());
    // The longest start that fits, found by halving: widths grow with length.
    let largest = |fits: &dyn Fn(usize) -> bool, max: usize| {
        let (mut lo, mut hi) = (0, max);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if fits(mid) { lo = mid } else { hi = mid - 1 }
        }
        lo
    };
    if tail_at > 0 && measure(&joined(0)) <= max_w {
        let n = largest(&|n| measure(&joined(n)) <= max_w, tail_at);
        return joined(n);
    }
    let end = |k: usize| format!("…{}", chars[chars.len() - k..].iter().collect::<String>());
    let k = largest(&|k| measure(&end(k)) <= max_w, chars.len());
    end(k)
}

fn draw_path_row(p: &Painter, r: RectF, label: &str, value: &str, reserve: f32, line: bool) {
    let u = p.u;
    let label_end = row_label(p, r, label, r.w * 0.4);
    let x = label_end + 14.0 * u;
    let end = r.right() - t::ROW_INSET * u - reserve - 8.0 * u;
    let (w, style) = (
        (end - x).max(0.0),
        Style::new(Font::Body, t::PATH_VALUE_SIZE * u).align(Align::End),
    );
    // A long folder is cut in the middle: its last name stays in sight.
    let shown = ellipsize_middle(value, w, |s| p.measure(s, style));
    p.text(&shown, RectF::new(x, r.y, w, r.h), style, t::BODY);
    if line {
        row_line(p, r);
    }
}

fn draw_list(p: &Painter, r: RectF, list: &InfoList) {
    let u = p.u;
    draw_glass(p, r);
    p.clip(r);
    let inner = glass_title(p, r, &list.title, Tone::Muted);
    let mut y = inner.y + (t::CARD_TITLE_H + t::CARD_TITLE_GAP) * u;
    let (label_size, value_size) = (t::ROW_LABEL_SIZE * u, t::ROW_VALUE_SIZE * u);
    for (i, row) in list.rows.iter().take(list.visible).enumerate() {
        let h = t::ROW_H * u;
        let label = row.label.to_uppercase();
        let label_style = Style::new(Font::Display, label_size).spaced(t::ROW_LABEL_SPACING);
        let label_w = p.measure(&label, label_style).min(inner.w * 0.5);
        p.text(
            &label,
            RectF::new(inner.x, y, label_w + p.px, h),
            label_style,
            t::MUTED,
        );
        let x = inner.x + label_w + 14.0 * u;
        p.text(
            &row.value,
            RectF::new(x, y, (inner.right() - x).max(0.0), h),
            Style::new(Font::Body, value_size).align(Align::End),
            tone_color(row.tone),
        );
        if i + 1 < list.visible || list.scroll_needed {
            p.fill_rect(
                RectF::new(inner.x, y + h - p.px, inner.w, p.px),
                t::ROW_LINE,
            );
        }
        y += h;
    }
    p.unclip();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One unit per character.
    fn chars(s: &str) -> f32 {
        s.chars().count() as f32
    }

    #[test]
    fn a_long_path_is_cut_in_the_middle() {
        let path = r"F:\Games\A very long folder name\that goes on\Grand Game";
        // It fits: as it is.
        assert_eq!(ellipsize_middle(path, 100.0, chars), path);
        assert_eq!(ellipsize_middle(path, chars(path), chars), path);
        // The start and the last folder's name stay; the middle goes.
        assert_eq!(
            ellipsize_middle(path, 30.0, chars),
            r"F:\Games\A very lo…\Grand Game"
        );
        assert_eq!(ellipsize_middle(path, 12.0, chars), r"…\Grand Game");
        // Too narrow even for the last name: its end stays.
        assert_eq!(ellipsize_middle(path, 6.0, chars), "… Game");
        // A separator at the end does not hide the last name.
        assert_eq!(
            ellipsize_middle(r"F:\Games\Very long name here\Grand Game\", 20.0, chars),
            r"F:\Game…\Grand Game\"
        );
        // No room at all: the ellipsis alone.
        assert_eq!(ellipsize_middle(path, 0.5, chars), "…");
    }
}
