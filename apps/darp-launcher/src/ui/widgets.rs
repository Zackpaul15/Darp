//! The parts a page is made of, and how each is drawn.
//!
//! [`Widget`] is pure data (a kind, an id and a rectangle in device pixels);
//! `pages::layout_page` makes them and tests them. The `draw` functions at the
//! bottom paint them through [`Painter`].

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
    /// A setting's ◀ value ▶ row, by its `settings_table` key.
    #[allow(
        dead_code,
        reason = "the Game settings page (Task 11) lays out these rows"
    )]
    Setting(&'static str),
}

/// What a small button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ButtonId {
    OpenLog,
    ZipLogs,
}

impl ButtonId {
    /// Every button, for the test that measures their labels.
    #[cfg(test)]
    pub const ALL: [ButtonId; 2] = [ButtonId::OpenLog, ButtonId::ZipLogs];

    pub fn label(self) -> &'static str {
        match self {
            ButtonId::OpenLog => "Open log",
            ButtonId::ZipLogs => "Zip logs",
        }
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
    /// A small rounded button (`theme::CHIP_W` wide).
    Button {
        label: String,
    },
    /// A setting changed with ◀ ▶ (Left/Right step it rather than moving
    /// the focus).
    #[allow(
        dead_code,
        reason = "the Game settings page (Task 11) lays out these rows"
    )]
    Stepper {
        label: String,
        value: String,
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
}

impl Widget {
    pub fn new(id: WidgetId, rect: RectF, kind: WidgetKind) -> Self {
        Self {
            id,
            rect,
            kind,
            focused: false,
            hover: 0.0,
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
                | WidgetKind::Stepper { .. }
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
        .filter(|w| matches!(w.kind, WidgetKind::Card(_) | WidgetKind::InfoList(_)))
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
    let radius = match w.kind {
        WidgetKind::Tab { .. } => t::TAB_RADIUS * u,
        WidgetKind::Button { .. } => w.rect.h / 2.0,
        _ => t::GLASS_RADIUS * u,
    };
    let gap = t::FOCUS_GAP * u;
    p.stroke_round(
        w.rect.inset(-gap),
        radius + gap,
        t::ACCENT,
        t::FOCUS_WIDTH * p.px,
    );
}

fn draw(p: &Painter, w: &Widget) {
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
        },
        WidgetKind::Tab { page, selected } => draw_tab(p, r, *page, *selected, w.hover),
        WidgetKind::Notice { text } => draw_notice(p, r, text),
        WidgetKind::PlayButton { enabled } => draw_play(p, r, *enabled, w.hover),
        WidgetKind::Card(card) => draw_card(p, r, card),
        WidgetKind::InfoList(list) => draw_list(p, r, list),
        WidgetKind::Button { label } => draw_button(p, r, label, w.hover),
        WidgetKind::Stepper { label, value } => draw_stepper(p, r, label, value, w.hover),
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
    for (line, tone) in &card.lines {
        let h = t::CARD_LINE_H * u;
        p.text(
            line,
            RectF::new(inner.x, y, inner.w, h),
            Style::new(Font::Body, t::CARD_TEXT_SIZE * u),
            tone_color(*tone),
        );
        y += h;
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

/// A ◀ value ▶ row: the label on the left, the value between two arrows on
/// the right.
fn draw_stepper(p: &Painter, r: RectF, label: &str, value: &str, hover: f32) {
    let u = p.u;
    if hover > 0.0 {
        p.fill_round(r, t::TAB_RADIUS * u, t::HOVER_SHEEN.fade(hover));
    }
    let pad = t::CARD_PAD_X * u;
    let label = label.to_uppercase();
    let label_style = Style::new(Font::Display, t::ROW_LABEL_SIZE * u).spaced(t::ROW_LABEL_SPACING);
    let label_w = p.measure(&label, label_style).min(r.w * 0.5);
    p.text(
        &label,
        RectF::new(r.x + pad, r.y, label_w + p.px, r.h),
        label_style,
        t::MUTED,
    );
    let arrow = 8.0 * u;
    let cy = r.y + r.h / 2.0;
    let right = r.right() - pad;
    let left = (r.x + pad + label_w + 14.0 * u).min(right - 2.0 * arrow);
    p.path(
        &[
            (left + arrow, cy - arrow / 2.0),
            (left + arrow, cy + arrow / 2.0),
            (left, cy),
        ],
        t::ACCENT,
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
        t::ACCENT,
        true,
        true,
        0.0,
    );
    let inside = left + arrow + 6.0 * u;
    p.text(
        value,
        RectF::new(
            inside,
            r.y,
            (right - arrow - 6.0 * u - inside).max(0.0),
            r.h,
        ),
        Style::new(Font::Body, t::ROW_VALUE_SIZE * u).align(Align::Center),
        t::BODY,
    );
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
