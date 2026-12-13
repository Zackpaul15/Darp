//! Where everything goes: the left column and each page, for a window size and
//! DPI. Pure (no Direct2D types), so it is tested here.

use super::content::{APPLY_CAPTION, NO_SETTINGS_FILE};
use super::theme::{self as t, CLIENT_HEIGHT, CLIENT_WIDTH, MIN_HEIGHT, MIN_WIDTH};
use super::widgets::{
    ButtonId, InfoList, SetupChoice, SetupPath, TextStyle, Widget, WidgetId, WidgetKind,
};
use super::{CardContent, Model, PageId, RectF, Row, Tone, refusal_card, session_card};

/// Device pixels per reference unit (`theme`) for a client area of `client`
/// device pixels at `dpi`.
///
/// Between the minimum size and the 1080×604 reference (in DIPs) everything
/// keeps its reference size and only the free space changes. Above the
/// reference it grows with the window, up to 1.5 times; below the minimum
/// (a DPI change can briefly leave a window there) it shrinks with it.
pub fn unit(client: RectF, dpi: f32) -> f32 {
    unit_for(
        client,
        dpi,
        (CLIENT_WIDTH, CLIENT_HEIGHT),
        (MIN_WIDTH, MIN_HEIGHT),
    )
}

/// [`unit`] for a window whose reference client size is `reference` and
/// smallest is `min` (DIPs).
pub fn unit_for(client: RectF, dpi: f32, reference: (i32, i32), min: (i32, i32)) -> f32 {
    let scale = dpi / 96.0;
    let (w, h) = (client.w / scale, client.h / scale);
    let (ref_w, ref_h) = (reference.0 as f32, reference.1 as f32);
    let (min_w, min_h) = (min.0 as f32, min.1 as f32);
    let k = if w >= ref_w && h >= ref_h {
        (w / ref_w).min(h / ref_h).min(1.5)
    } else if w < min_w || h < min_h {
        (w / min_w).min(h / min_h).max(0.0)
    } else {
        1.0
    };
    k * scale
}

/// The left column, in device pixels.
pub fn column_rect(client: RectF) -> RectF {
    RectF::new(client.x, client.y, client.w * t::COLUMN_SHARE, client.h)
}

/// The page's area right of the left column, in device pixels.
pub fn content_rect(client: RectF) -> RectF {
    RectF::new(
        client.x + client.w * t::CONTENT_LEFT,
        client.y + client.h * t::CONTENT_TOP,
        client.w * (1.0 - t::CONTENT_LEFT - t::CONTENT_RIGHT),
        client.h * (1.0 - 2.0 * t::CONTENT_TOP),
    )
}

/// Every widget of `page` (the left column included) for a client area of
/// `client` device pixels at `dpi`.
pub fn layout_page(page: PageId, client: RectF, dpi: f32, model: &Model) -> Vec<Widget> {
    let u = unit(client, dpi);
    let mut out = column(page, client, u, model);
    let content = content_rect(client);
    match page {
        PageId::Play => play(content, u, model, &mut out),
        PageId::GameSettings => settings_page(content, u, model, &mut out),
        PageId::Tools => tools_page(content, u, model, &mut out),
        PageId::Setup => setup_page(content, u, model, &mut out),
    }
    let amount = |list: &[(WidgetId, f32)], id: WidgetId| {
        list.iter()
            .find(|(w, _)| *w == id)
            .map_or(0.0, |&(_, amount)| amount)
    };
    for w in &mut out {
        w.focused = model.focus == Some(w.id);
        w.hover = amount(&model.hover, w.id);
        w.press = amount(&model.pressed, w.id);
    }
    out
}

/// The Game settings page: the seven ◀ ▶ rows in a box; under it the All
/// graphics settings… button with the line saying when changes apply beside
/// it; then the page's message.
fn settings_page(content: RectF, u: f32, model: &Model, out: &mut Vec<Widget>) {
    let heights: Vec<f32> = model
        .quick
        .iter()
        .map(|r| row_height(r.note.is_some(), u))
        .collect();
    let (glass, rows) = glass_box(
        PageId::GameSettings,
        content,
        t::SETTINGS_MAX_W,
        u,
        &heights,
    );
    out.push(glass.clone());
    let last = model.quick.len().saturating_sub(1);
    for (i, (row, rect)) in model.quick.iter().zip(rows).enumerate() {
        out.push(Widget::new(
            WidgetId::Setting(row.key),
            rect,
            WidgetKind::ArrowRow {
                label: row.label.to_owned(),
                value: row.value.clone(),
                note: row.note.clone(),
                enabled: row.editable && !model.settings_missing,
                line: i != last,
                changed: false,
                selected: false,
            },
        ));
    }
    let button = RectF::new(
        glass.rect.x,
        glass.rect.bottom() + t::CAPTION_GAP * u,
        ButtonId::AllSettings.width() * u,
        t::CHIP_H * u,
    );
    out.push(Widget::new(
        WidgetId::Button(ButtonId::AllSettings),
        button,
        WidgetKind::Button {
            label: ButtonId::AllSettings.label().to_owned(),
        },
    ));
    let caption_x = button.right() + t::CHIP_GAP * u;
    let caption = RectF::new(
        caption_x,
        button.y + (button.h - t::CAPTION_H * u) / 2.0,
        (glass.rect.right() - caption_x).max(0.0),
        t::CAPTION_H * u,
    );
    out.push(Widget::new(
        WidgetId::Caption,
        caption,
        WidgetKind::Text {
            text: APPLY_CAPTION.to_owned(),
            style: TextStyle::Caption,
        },
    ));
    let missing = model
        .settings_missing
        .then(|| (NO_SETTINGS_FILE.to_owned(), Tone::Warn));
    let above = RectF::new(glass.rect.x, button.y, glass.rect.w, button.h);
    message(PageId::GameSettings, above, u, model, missing, out);
}

/// The Tools page: its rows in a box, or the Clear cache confirmation in
/// their place; then the page's message.
fn tools_page(content: RectF, u: f32, model: &Model, out: &mut Vec<Widget>) {
    let above = if let Some(card) = &model.confirm {
        let w = content.w.min(t::LIST_MAX_W * u);
        let h = card_height(card, w, u).min(content.h).max(0.0);
        let rect = RectF::new(content.x, content.y, w, h);
        let buttons = card_buttons(card, rect, u);
        out.push(Widget::new(
            WidgetId::Confirm,
            rect,
            WidgetKind::Card(card.clone()),
        ));
        out.extend(buttons);
        rect
    } else {
        let heights = vec![t::ROW_H * u; model.tools.len()];
        let (glass, rows) = glass_box(PageId::Tools, content, t::LIST_MAX_W, u, &heights);
        out.push(glass.clone());
        let last = model.tools.len().saturating_sub(1);
        for (i, (row, rect)) in model.tools.iter().zip(rows).enumerate() {
            out.push(Widget::new(
                WidgetId::Tool(row.id),
                rect,
                WidgetKind::ToolRow {
                    tool: row.id,
                    label: row.label.to_owned(),
                    note: row.note.to_owned(),
                    busy: row.busy,
                    line: i != last,
                },
            ));
        }
        glass.rect
    };
    message(PageId::Tools, above, u, model, None, out);
}

/// The Setup page: game folder, console preset, controls and background
/// picture in a box; then the page's message.
fn setup_page(content: RectF, u: f32, model: &Model, out: &mut Vec<Widget>) {
    let setup = &model.setup;
    let heights = vec![t::ROW_H * u; 4];
    let (glass, rows) = glass_box(PageId::Setup, content, t::LIST_MAX_W, u, &heights);
    out.push(glass.clone());
    let folder = setup
        .game_dir
        .clone()
        .unwrap_or_else(|| "Not chosen".to_owned());
    path_row(
        (SetupPath::GameFolder, "Game folder", folder),
        rows[0],
        &[ButtonId::Browse],
        true,
        u,
        out,
    );
    let choices = [
        (SetupChoice::Preset, "Console preset", setup.preset.label()),
        (SetupChoice::Controls, "Controls", setup.controls.label()),
    ];
    for ((id, label, value), rect) in choices.into_iter().zip(&rows[1..3]) {
        out.push(Widget::new(
            WidgetId::Choice(id),
            *rect,
            WidgetKind::ArrowRow {
                label: label.to_owned(),
                value: value.to_owned(),
                note: None,
                enabled: true,
                line: true,
                changed: false,
                selected: false,
            },
        ));
    }
    let buttons: &[ButtonId] = if setup.background == super::content::BackgroundState::Default {
        &[ButtonId::ChooseBackground]
    } else {
        &[ButtonId::ChooseBackground, ButtonId::DefaultBackground]
    };
    path_row(
        (
            SetupPath::Background,
            "Background picture",
            setup.background.text().to_owned(),
        ),
        rows[3],
        buttons,
        false,
        u,
        out,
    );
    message(PageId::Setup, glass.rect, u, model, None, out);
}

/// A Setup row (its id, label and the name it shows) with `buttons` at its
/// right; `line`: a hairline under it.
fn path_row(
    (id, label, value): (SetupPath, &str, String),
    rect: RectF,
    buttons: &[ButtonId],
    line: bool,
    u: f32,
    out: &mut Vec<Widget>,
) {
    let h = t::CHIP_H * u;
    let y = rect.y + (rect.h - h) / 2.0;
    let mut x = rect.right() - t::ROW_INSET * u;
    let mut chips = Vec::new();
    for &button in buttons.iter().rev() {
        let w = button.width() * u;
        x -= w;
        chips.push(Widget::new(
            WidgetId::Button(button),
            RectF::new(x, y, w, h),
            WidgetKind::Button {
                label: button.label().to_owned(),
            },
        ));
        x -= t::CHIP_GAP * u;
    }
    chips.reverse();
    out.push(Widget::new(
        WidgetId::Path(id),
        rect,
        WidgetKind::PathRow {
            label: label.to_owned(),
            value,
            reserve: rect.right() - t::ROW_INSET * u - x - t::CHIP_GAP * u,
            line,
        },
    ));
    out.extend(chips);
}

/// A row's height: one line, or with its note under it.
fn row_height(note: bool, u: f32) -> f32 {
    u * (t::ROW_H + if note { t::NOTE_EXTRA } else { 0.0 })
}

/// A glass box titled with the page's name at the top of `content`, at most
/// `max_w` units wide, holding rows of `heights`; returns it and its rows.
fn glass_box(
    page: PageId,
    content: RectF,
    max_w: f32,
    u: f32,
    heights: &[f32],
) -> (Widget, Vec<RectF>) {
    let header = u * (t::CARD_PAD_Y + t::CARD_TITLE_H + t::CARD_TITLE_GAP);
    let foot = u * t::CARD_PAD_Y;
    let w = content.w.min(max_w * u);
    let h = (header + heights.iter().sum::<f32>() + foot).min(content.h);
    let glass = RectF::new(content.x, content.y, w, h);
    let inset = (t::CARD_PAD_X - t::ROW_INSET) * u;
    let mut y = glass.y + header;
    let rows = heights
        .iter()
        .map(|&row_h| {
            let rect = RectF::new(glass.x + inset, y, (w - 2.0 * inset).max(0.0), row_h);
            y += row_h;
            rect
        })
        .collect();
    let widget = Widget::new(
        WidgetId::List(page),
        glass,
        WidgetKind::Glass {
            title: page.label().to_owned(),
        },
    );
    (widget, rows)
}

/// The page's message under `above`: `fixed` (a state of the page), else
/// the model's last message when it belongs to `page`.
fn message(
    page: PageId,
    above: RectF,
    u: f32,
    model: &Model,
    fixed: Option<(String, Tone)>,
    out: &mut Vec<Widget>,
) {
    let shown = fixed.or_else(|| {
        model
            .message
            .as_ref()
            .filter(|m| m.page == page)
            .map(|m| (m.text.clone(), m.tone))
    });
    if let Some((text, tone)) = shown {
        out.push(Widget::new(
            WidgetId::Message,
            RectF::new(
                above.x,
                above.bottom() + t::MESSAGE_GAP * u,
                above.w,
                t::MESSAGE_H * u,
            ),
            WidgetKind::Text {
                text,
                style: TextStyle::Message(tone),
            },
        ));
    }
}

/// Where a ◀ value ▶ row's value and arrows go: the right part of its first
/// line.
pub fn arrow_value_rect(row: RectF, u: f32) -> RectF {
    let w = (t::ARROW_VALUE_W * u).min(row.w * t::ARROW_VALUE_SHARE);
    RectF::new(
        row.right() - t::ROW_INSET * u - w,
        row.y,
        w,
        (t::ROW_H * u).min(row.h),
    )
}

/// The step a click at `x` on ◀ ▶ row `row` asks for: -1 on the left half
/// of its value (the ◀ side), +1 anywhere else.
pub fn arrow_step_at(row: RectF, u: f32, x: f32) -> i32 {
    let v = arrow_value_rect(row, u);
    if x >= v.x && x < v.x + v.w / 2.0 {
        -1
    } else {
        1
    }
}

/// The left column: backdrop, DARP, the version, and the four tabs.
fn column(page: PageId, client: RectF, u: f32, model: &Model) -> Vec<Widget> {
    let col = column_rect(client);
    let pad_x = client.w * t::COLUMN_PAD_X;
    let pad_top = (client.w * t::COLUMN_PAD_TOP).min(client.h * t::COLUMN_PAD_TOP_MAX);
    let inner = col.w - 2.0 * pad_x;
    let title = RectF::new(col.x + pad_x, col.y + pad_top, inner, t::TITLE_H * u);
    let version = RectF::new(
        title.x,
        title.bottom() + t::VERSION_GAP * u,
        inner,
        t::VERSION_H * u,
    );
    let mut out = vec![
        Widget::new(WidgetId::Column, col, WidgetKind::Panel),
        Widget::new(
            WidgetId::Title,
            title,
            WidgetKind::Text {
                text: "DARP".to_owned(),
                style: TextStyle::Title,
            },
        ),
        Widget::new(
            WidgetId::Version,
            version,
            WidgetKind::Text {
                text: model.version.clone(),
                style: TextStyle::Version,
            },
        ),
    ];
    let mut y = version.bottom() + t::NAV_GAP * u;
    for tab in PageId::ALL {
        let rect = RectF::new(title.x, y, inner, t::TAB_H * u);
        out.push(Widget::new(
            WidgetId::Tab(tab),
            rect,
            WidgetKind::Tab {
                page: tab,
                selected: tab == page,
            },
        ));
        y = rect.bottom() + t::TAB_GAP * u;
    }
    out
}

/// The Play page: the notice over both sides; Play, its status line and Last
/// session on the left (the wider side); System on the right.
fn play(content: RectF, u: f32, model: &Model, out: &mut Vec<Widget>) {
    let mut y = content.y;
    if let Some(text) = &model.notice {
        let rect = RectF::new(content.x, y, content.w, t::NOTICE_H * u);
        out.push(Widget::new(
            WidgetId::Notice,
            rect,
            WidgetKind::Notice { text: text.clone() },
        ));
        y = rect.bottom() + t::GAP * u;
    }
    let gap = t::COLUMN_GAP * u;
    let left_w = (content.w - gap) * t::PLAY_SIDE_FLEX / (t::PLAY_SIDE_FLEX + 1.0);
    let right_x = content.x + left_w + gap;

    let play = RectF::new(content.x, y, left_w, t::PLAY_H * u);
    out.push(Widget::new(
        WidgetId::Play,
        play,
        WidgetKind::PlayButton {
            enabled: !model.running,
        },
    ));
    let status = RectF::new(
        content.x,
        play.bottom() + t::STATUS_GAP * u,
        left_w,
        t::STATUS_H * u,
    );
    out.push(Widget::new(
        WidgetId::Status,
        status,
        WidgetKind::Text {
            text: model.status.clone(),
            style: TextStyle::Status,
        },
    ));
    // A refused Play takes the card's place (`refusal_card`).
    let card = match &model.refusal {
        Some(text) => refusal_card(text),
        None => session_card(model.last_session.as_ref()),
    };
    let card_y = status.bottom() + t::GAP * u;
    let card_h = card_height(&card, left_w, u)
        .min(content.bottom() - card_y)
        .max(0.0);
    let card_rect = RectF::new(content.x, card_y, left_w, card_h);
    let buttons = card_buttons(&card, card_rect, u);
    out.push(Widget::new(
        WidgetId::LastSession,
        card_rect,
        WidgetKind::Card(card),
    ));
    out.extend(buttons);
    out.push(info_list(
        WidgetId::System,
        "System",
        &model.system,
        RectF::new(right_x, y, content.right() - right_x, content.bottom() - y),
        u,
    ));
}

/// A card's buttons, in a row under its lines; those the card is too small
/// to hold are left out.
fn card_buttons(card: &CardContent, rect: RectF, u: f32) -> Vec<Widget> {
    let y = rect.y
        + u * (t::CARD_PAD_Y
            + t::CARD_TITLE_H
            + t::CARD_TITLE_GAP
            + card_rows(card, rect.w, u) * t::CARD_LINE_H
            + t::CHIP_GAP);
    let h = t::CHIP_H * u;
    let mut x = rect.x + t::CARD_PAD_X * u;
    let mut out = Vec::new();
    for &button in &card.buttons {
        let chip = RectF::new(x, y, button.width() * u, h);
        if chip.right() > rect.right() - t::CARD_PAD_X * u || chip.bottom() > rect.bottom() {
            break;
        }
        out.push(Widget::new(
            WidgetId::Button(button),
            chip,
            WidgetKind::Button {
                label: button.label().to_owned(),
            },
        ));
        x = chip.right() + t::CHIP_GAP * u;
    }
    out
}

/// A character's width at most, in ems of the card text, for counting the
/// rows a wrapping card needs: wider than Barlow's average, so the count is
/// never short (a row too many only leaves space).
const WRAP_CHAR_EM: f32 = 0.62;

/// The rows a card `w` wide gives its lines: one each, or for a wrapping
/// card as many as each line's characters need at [`WRAP_CHAR_EM`].
pub fn card_rows(card: &CardContent, w: f32, u: f32) -> f32 {
    if !card.wrap {
        return card.lines.len() as f32;
    }
    let inner = (w - 2.0 * t::CARD_PAD_X * u).max(1.0);
    let per_char = t::CARD_TEXT_SIZE * WRAP_CHAR_EM * u;
    card.lines
        .iter()
        .map(|(line, _)| {
            (line.chars().count() as f32 * per_char / inner)
                .ceil()
                .max(1.0)
        })
        .sum()
}

/// The height a card `w` wide needs for its title, lines and buttons.
pub fn card_height(card: &CardContent, w: f32, u: f32) -> f32 {
    let buttons = if card.buttons.is_empty() {
        0.0
    } else {
        t::CHIP_GAP + t::CHIP_H
    };
    u * (2.0 * t::CARD_PAD_Y
        + t::CARD_TITLE_H
        + t::CARD_TITLE_GAP
        + card_rows(card, w, u) * t::CARD_LINE_H
        + buttons)
}

/// A list box at the top of `area`, as tall as its rows need, or cut to the
/// rows that fit in `area` (then it reports `scroll_needed`).
fn info_list(id: WidgetId, title: &str, rows: &[Row], area: RectF, u: f32) -> Widget {
    let header = u * (t::CARD_PAD_Y + t::CARD_TITLE_H + t::CARD_TITLE_GAP);
    let foot = u * t::CARD_PAD_Y;
    let row = u * t::ROW_H;
    let natural = header + rows.len() as f32 * row + foot;
    let (visible, h) = if natural <= area.h {
        (rows.len(), natural)
    } else {
        let fit = ((area.h - header - foot) / row).floor().max(0.0) as usize;
        let fit = fit.min(rows.len());
        (fit, (header + fit as f32 * row + foot).min(area.h).max(0.0))
    };
    Widget::new(
        id,
        RectF::new(area.x, area.y, area.w, h),
        WidgetKind::InfoList(InfoList {
            title: title.to_owned(),
            rows: rows.to_vec(),
            visible,
            scroll_needed: visible < rows.len(),
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Exit, Summary};
    use crate::settings_table::QUICK_KEYS;
    use crate::ui::content::{
        BackgroundState, Busy, Controls, Preset, QuickRow, SetupModel, ToolId, tool_rows,
    };
    use crate::ui::widgets::{ButtonId, SetupChoice, SetupPath, WidgetId, WidgetKind};
    use crate::ui::{Message, Row, Tone};
    use std::path::PathBuf;
    use std::time::Duration;

    fn rows(labels: &[&str]) -> Vec<Row> {
        labels
            .iter()
            .map(|l| Row::new(l, "Some value here", Tone::Body))
            .collect()
    }

    /// Every quick row with a note: the tallest Game settings page.
    fn quick() -> Vec<QuickRow> {
        QUICK_KEYS
            .iter()
            .map(|&key| QuickRow {
                key,
                label: crate::settings_table::find(key).unwrap().label,
                value: "2560x1440".to_owned(),
                note: Some((
                    "LARP_RESOLUTION is set but not a valid value; the file is used".to_owned(),
                    Tone::Warn,
                )),
                editable: true,
            })
            .collect()
    }

    /// The fullest pages: on Play a notice, a bad last session (two lines
    /// and buttons) and six System rows; every quick row with a note; all
    /// Tools rows; a custom background (two buttons); a message on each.
    fn model(page: PageId) -> Model {
        Model {
            version: "v1.3.1-darp.1".to_owned(),
            system: rows(&["CPU", "GPU", "VRAM", "RAM", "Upscaler", "Shader cache"]),
            notice: Some("Test switch on: LARP_D3D12_DRED=1".to_owned()),
            status: "Ready to play".to_owned(),
            last_session: Some(Summary {
                played: Duration::from_secs(420),
                exit: Exit::Code(1),
                errors: Some(281),
                stalls: 0,
                recovered: 0,
                crash: Some(PathBuf::from("larp-1-2-3-0-crash.dmp")),
                log: Some(PathBuf::from("play-1.log")),
                backup: Some("Backup FAILED: disk full".to_owned()),
            }),
            quick: quick(),
            tools: tool_rows(true, Busy::default()),
            setup: SetupModel {
                game_dir: Some(r"F:\Games\A very long folder name\that goes on\game".to_owned()),
                preset: Preset::Auto,
                controls: Controls::Auto,
                background: BackgroundState::Custom,
            },
            message: (page != PageId::Play)
                .then(|| Message::new(page, "Saves backed up to somewhere", Tone::Good)),
            ..Model::new(page)
        }
    }

    fn find(widgets: &[Widget], id: WidgetId) -> &Widget {
        widgets
            .iter()
            .find(|w| w.id == id)
            .unwrap_or_else(|| panic!("no {id:?} in {widgets:#?}"))
    }

    /// The rows each page other than Play shows, in order: the interactive
    /// ones and the Setup path rows.
    fn page_rows(page: PageId) -> Vec<WidgetId> {
        match page {
            PageId::Play => Vec::new(),
            PageId::GameSettings => QUICK_KEYS.iter().map(|&k| WidgetId::Setting(k)).collect(),
            PageId::Tools => [
                ToolId::BackUp,
                ToolId::ViewSaves,
                ToolId::OpenLogs,
                ToolId::ZipLogs,
                ToolId::F11Pictures,
                ToolId::Fsr,
                ToolId::ClearCache,
                ToolId::CheckUpdates,
            ]
            .map(WidgetId::Tool)
            .to_vec(),
            PageId::Setup => vec![
                WidgetId::Path(SetupPath::GameFolder),
                WidgetId::Button(ButtonId::Browse),
                WidgetId::Choice(SetupChoice::Preset),
                WidgetId::Choice(SetupChoice::Controls),
                WidgetId::Path(SetupPath::Background),
                WidgetId::Button(ButtonId::ChooseBackground),
                WidgetId::Button(ButtonId::DefaultBackground),
            ],
        }
    }

    const SIZES: [(f32, f32, f32); 5] = [
        (1080.0, 604.0, 96.0),
        (800.0, 520.0, 96.0),
        (1620.0, 906.0, 144.0),
        // The real minimum at 150 %: 800×520 DIPs.
        (1200.0, 780.0, 144.0),
        // Smaller than Windows allows at 150 %: the worst case.
        (800.0, 520.0, 144.0),
    ];

    #[test]
    fn left_column_is_22_percent_with_four_tabs_in_order() {
        for (w, h, dpi) in SIZES {
            let client = RectF::new(0.0, 0.0, w, h);
            for page in PageId::ALL {
                let widgets = layout_page(page, client, dpi, &model(page));
                let column = find(&widgets, WidgetId::Column);
                assert_eq!(column.kind, WidgetKind::Panel);
                assert!(
                    (column.rect.w - 0.22 * w).abs() < 0.5,
                    "column {:?} at {w}x{h}",
                    column.rect
                );
                assert_eq!(column.rect.h, h);

                let tabs: Vec<&Widget> = widgets
                    .iter()
                    .filter(|w| matches!(w.kind, WidgetKind::Tab { .. }))
                    .collect();
                let order: Vec<WidgetId> = tabs.iter().map(|t| t.id).collect();
                assert_eq!(
                    order,
                    PageId::ALL.map(WidgetId::Tab),
                    "tabs Play, Game settings, Tools, Setup"
                );
                for pair in tabs.windows(2) {
                    assert!(pair[0].rect.bottom() <= pair[1].rect.y, "{pair:?}");
                }
                for tab in &tabs {
                    assert!(column.rect.contains(&tab.rect), "{tab:?} at {w}x{h}");
                    let selected = matches!(tab.kind, WidgetKind::Tab { selected: true, .. });
                    assert_eq!(selected, tab.id == WidgetId::Tab(page));
                }
                let title = find(&widgets, WidgetId::Title);
                let version = find(&widgets, WidgetId::Version);
                assert!(title.rect.bottom() <= version.rect.y);
                assert!(version.rect.bottom() <= tabs[0].rect.y);
            }
        }
    }

    #[test]
    fn pages_fit_at_min_size_150_percent() {
        // The minimum at 100 % and at 150 % (800×520 DIPs), and the smaller
        // worst case at 150 %.
        for (width, height, dpi) in [
            (800.0, 520.0, 96.0),
            (1200.0, 780.0, 144.0),
            (800.0, 520.0, 144.0),
        ] {
            let client = RectF::new(0.0, 0.0, width, height);
            let content = content_rect(client);
            let column = column_rect(client);
            assert!(column.right() <= content.x);
            for page in PageId::ALL {
                let mut m = model(page);
                for confirm in [false, true] {
                    if confirm {
                        if page != PageId::Tools {
                            continue;
                        }
                        m.confirm = Some(crate::ui::content::clear_confirm(&plan()));
                    }
                    let widgets = layout_page(page, client, dpi, &m);
                    assert!(widgets.len() > 6, "{page:?} has a page");
                    for w in &widgets {
                        let area = if w.in_column() { column } else { content };
                        assert!(area.contains(&w.rect), "{page:?}: {w:#?} outside {area:?}");
                        assert!(w.rect.w > 0.0 && w.rect.h > 0.0, "{page:?}: {w:?} is empty");
                    }
                    let interactive: Vec<&Widget> =
                        widgets.iter().filter(|w| w.interactive()).collect();
                    for (i, a) in interactive.iter().enumerate() {
                        for b in &interactive[i + 1..] {
                            assert!(!a.rect.overlaps(&b.rect), "{page:?}: {a:?} overlaps {b:?}");
                        }
                    }
                    for w in &widgets {
                        if let WidgetKind::InfoList(list) = &w.kind {
                            assert!(list.visible <= list.rows.len());
                            assert_eq!(list.scroll_needed, list.visible < list.rows.len());
                        }
                    }
                    // Every row of the page is there: nothing is cut, so no
                    // page needs to scroll.
                    let expected = if confirm {
                        vec![
                            WidgetId::Confirm,
                            WidgetId::Button(ButtonId::ClearConfirm),
                            WidgetId::Button(ButtonId::ClearCancel),
                        ]
                    } else {
                        page_rows(page)
                    };
                    for id in expected {
                        find(&widgets, id);
                    }
                    if page == PageId::GameSettings {
                        find(&widgets, WidgetId::Button(ButtonId::AllSettings));
                    }
                    if page == PageId::Play {
                        // The bad session's card buttons.
                        let card = find(&widgets, WidgetId::LastSession).rect;
                        for id in [
                            ButtonId::OpenLog,
                            ButtonId::ZipLogs,
                            ButtonId::OpenDumpFolder,
                        ] {
                            let b = find(&widgets, WidgetId::Button(id)).rect;
                            assert!(card.contains(&b), "{id:?} {b:?} outside {card:?}");
                        }
                    } else {
                        find(&widgets, WidgetId::Message);
                    }
                }
            }
        }
    }

    #[test]
    fn a_refusal_takes_the_session_card_and_wraps_to_fit() {
        let text = format!(
            "Launch blocked: runtime is f51fab80… but runtime-sha256.txt pins 00000000…. \
             The build folder changed without a promotion. {}",
            r"F:\A very long folder name\that goes on and on\bin\larp.exe"
        );
        for (w, h, dpi) in [
            (800.0, 520.0, 96.0),
            (1080.0, 604.0, 96.0),
            (1200.0, 780.0, 144.0),
        ] {
            let mut m = model(PageId::Play);
            m.refusal = Some(text.clone());
            let client = RectF::new(0.0, 0.0, w, h);
            let widgets = layout_page(PageId::Play, client, dpi, &m);
            let card = find(&widgets, WidgetId::LastSession);
            let WidgetKind::Card(content) = &card.kind else {
                panic!("{card:?}");
            };
            // The refusal, not the last session's summary or its buttons.
            assert_eq!(content.title, "Play was blocked");
            assert_eq!(content.lines[0].0, text);
            assert!(!widgets.iter().any(|w| matches!(w.id, WidgetId::Button(_))));
            // Tall enough for every row the message takes.
            let u = unit(client, dpi);
            let rows = card_rows(content, card.rect.w, u);
            assert!(rows >= 2.0, "{w}x{h}: {rows}");
            assert!((card.rect.h - card_height(content, card.rect.w, u)).abs() < 0.01);
        }
    }

    /// A Clear cache plan with long paths and an earlier copy.
    fn plan() -> crate::cache_clear::ClearPlan {
        let base = r"F:\GTA6-Port\runtime\profiles\test\launcher-v3\cache";
        crate::cache_clear::ClearPlan {
            target: PathBuf::from(format!(r"{base}\pipelines")),
            aside: PathBuf::from(format!(r"{base}\pipelines-cleared-20261212-1430")),
            previous: vec![PathBuf::from(format!(
                r"{base}\pipelines-cleared-20261201-0900"
            ))],
            size_bytes: 6_120_328_397,
            keeps_seed_link: true,
            root: PathBuf::from(r"F:\GTA6-Port\runtime\profiles\test\launcher-v3"),
            cache_dir: PathBuf::from(base),
        }
    }

    #[test]
    fn new_pages_lay_out_their_rows_in_order_inside_their_box() {
        for (w, h, dpi) in SIZES {
            let client = RectF::new(0.0, 0.0, w, h);
            let content = content_rect(client);
            for page in [PageId::GameSettings, PageId::Tools, PageId::Setup] {
                let widgets = layout_page(page, client, dpi, &model(page));
                let glass = find(&widgets, WidgetId::List(page));
                assert!(
                    matches!(&glass.kind, WidgetKind::Glass { title } if title == page.label())
                );
                assert!((glass.rect.y - content.y).abs() < 0.5, "at the top");
                let ids = page_rows(page);
                let mut last_bottom = glass.rect.y;
                let mut last_row: Option<RectF> = None;
                for id in &ids {
                    let r = find(&widgets, *id).rect;
                    assert!(
                        glass.rect.contains(&r),
                        "{page:?} {id:?} {r:?} outside {glass:?}"
                    );
                    if let WidgetId::Button(_) = id {
                        // A path row's buttons sit inside it, at its right.
                        let row = last_row.expect("a button follows its row");
                        assert!(row.contains(&r), "{id:?} {r:?} outside its row {row:?}");
                    } else {
                        assert!(r.y >= last_bottom - 0.01, "{page:?} {id:?} out of order");
                        last_bottom = r.bottom();
                        last_row = Some(r);
                    }
                }
                // The page's widgets after the box: its message (and on Game
                // settings, first, the line saying when changes apply).
                let message = find(&widgets, WidgetId::Message);
                assert!(message.rect.y >= glass.rect.bottom());
                assert!(matches!(
                    message.kind,
                    WidgetKind::Text {
                        style: TextStyle::Message(Tone::Good),
                        ..
                    }
                ));
                if page == PageId::GameSettings {
                    let caption = find(&widgets, WidgetId::Caption);
                    assert!(caption.rect.y >= glass.rect.bottom());
                    assert!(message.rect.y >= caption.rect.bottom());
                    // All graphics settings… under the box, after its last
                    // row in the focus order, the caption beside it.
                    let button = find(&widgets, WidgetId::Button(ButtonId::AllSettings));
                    assert!(button.rect.y >= glass.rect.bottom());
                    assert!((button.rect.x - glass.rect.x).abs() < 0.01);
                    assert!(button.rect.right() <= caption.rect.x);
                    assert!(
                        caption.rect.y >= button.rect.y
                            && caption.rect.bottom() <= button.rect.bottom()
                    );
                    assert!(caption.rect.right() <= glass.rect.right() + 0.01);
                    assert!(message.rect.y >= button.rect.bottom());
                    let order: Vec<WidgetId> = widgets
                        .iter()
                        .filter(|w| w.interactive() && !w.in_column())
                        .map(|w| w.id)
                        .collect();
                    assert_eq!(order.last(), Some(&WidgetId::Button(ButtonId::AllSettings)));
                    assert_eq!(order.len(), QUICK_KEYS.len() + 1);
                    assert!(matches!(
                        &caption.kind,
                        WidgetKind::Text { text, style: TextStyle::Caption }
                            if text == crate::ui::content::APPLY_CAPTION
                    ));
                }
            }
        }

        // Each quick row shows the model's row; a row that cannot be changed
        // is drawn so, and its note goes with it.
        let client = RectF::new(0.0, 0.0, 1080.0, 604.0);
        let mut m = model(PageId::GameSettings);
        m.quick[1].editable = false;
        m.quick[1].note = Some(("Set by LARP_FRAME_RATE".to_owned(), Tone::Muted));
        m.quick[2].note = None;
        m.message = None;
        let widgets = layout_page(PageId::GameSettings, client, 96.0, &m);
        let row = |i: usize| find(&widgets, WidgetId::Setting(QUICK_KEYS[i]));
        assert!(matches!(
            &row(1).kind,
            WidgetKind::ArrowRow { label, enabled: false, note: Some((n, Tone::Muted)), .. }
                if label == "Frame-rate cap" && n == "Set by LARP_FRAME_RATE"
        ));
        // A note makes its row taller.
        assert!(row(1).rect.h > row(2).rect.h);
        // The last row has no line under it.
        assert!(matches!(
            row(6).kind,
            WidgetKind::ArrowRow { line: false, .. }
        ));
        assert!(matches!(
            row(0).kind,
            WidgetKind::ArrowRow { line: true, .. }
        ));
        // No message: none drawn.
        assert!(widgets.iter().all(|w| w.id != WidgetId::Message));
        // A message of another page is not shown here.
        m.message = Some(Message::new(PageId::Tools, "x", Tone::Bad));
        let widgets = layout_page(PageId::GameSettings, client, 96.0, &m);
        assert!(widgets.iter().all(|w| w.id != WidgetId::Message));
        // No settings.ini: the page says how one is made, in place of a message.
        m.settings_missing = true;
        let widgets = layout_page(PageId::GameSettings, client, 96.0, &m);
        assert!(matches!(
            &find(&widgets, WidgetId::Message).kind,
            WidgetKind::Text { text, style: TextStyle::Message(Tone::Warn) }
                if text == crate::ui::content::NO_SETTINGS_FILE
        ));

        // Setup: the default background has no "Use default"; the values
        // are the model's.
        let mut m = model(PageId::Setup);
        m.setup.background = BackgroundState::Default;
        m.setup.preset = Preset::SeriesX;
        m.setup.game_dir = None;
        let widgets = layout_page(PageId::Setup, client, 96.0, &m);
        assert!(
            widgets
                .iter()
                .all(|w| w.id != WidgetId::Button(ButtonId::DefaultBackground))
        );
        assert!(matches!(
            &find(&widgets, WidgetId::Choice(SetupChoice::Preset)).kind,
            WidgetKind::ArrowRow { value, enabled: true, .. } if value == "Series X"
        ));
        assert!(matches!(
            &find(&widgets, WidgetId::Path(SetupPath::Background)).kind,
            WidgetKind::PathRow { value, .. } if value == "Default"
        ));
        assert!(matches!(
            &find(&widgets, WidgetId::Path(SetupPath::GameFolder)).kind,
            WidgetKind::PathRow { value, .. } if value == "Not chosen"
        ));

        // Tools: a busy row says so.
        let mut m = model(PageId::Tools);
        m.tools = tool_rows(
            false,
            Busy {
                backup: true,
                ..Busy::default()
            },
        );
        let widgets = layout_page(PageId::Tools, client, 96.0, &m);
        assert!(matches!(
            &find(&widgets, WidgetId::Tool(ToolId::BackUp)).kind,
            WidgetKind::ToolRow { busy: true, note, .. } if note == "Backing up…"
        ));
        assert!(matches!(
            &find(&widgets, WidgetId::Tool(ToolId::Fsr)).kind,
            WidgetKind::ToolRow { label, .. } if label == "Install FSR 4"
        ));

        // The pressed look follows the model, as hover does.
        let mut m = model(PageId::Tools);
        m.pressed = vec![(WidgetId::Tool(ToolId::ZipLogs), 0.5)];
        let widgets = layout_page(PageId::Tools, client, 96.0, &m);
        assert_eq!(find(&widgets, WidgetId::Tool(ToolId::ZipLogs)).press, 0.5);
        assert_eq!(find(&widgets, WidgetId::Tool(ToolId::OpenLogs)).press, 0.0);
    }

    #[test]
    fn clear_confirmation_replaces_the_tools_rows() {
        let client = RectF::new(0.0, 0.0, 1080.0, 604.0);
        let mut m = model(PageId::Tools);
        m.confirm = Some(crate::ui::content::clear_confirm(&plan()));
        let widgets = layout_page(PageId::Tools, client, 96.0, &m);
        assert!(
            widgets
                .iter()
                .all(|w| !matches!(w.id, WidgetId::Tool(_) | WidgetId::List(_)))
        );
        let card = find(&widgets, WidgetId::Confirm);
        assert!(matches!(&card.kind, WidgetKind::Card(c) if c.title == "Clear the shader cache?"));
        let yes = find(&widgets, WidgetId::Button(ButtonId::ClearConfirm)).rect;
        let no = find(&widgets, WidgetId::Button(ButtonId::ClearCancel)).rect;
        assert!(card.rect.contains(&yes) && card.rect.contains(&no));
        assert!(yes.right() <= no.x, "Clear cache, then Cancel");
        // Each button is as wide as its own label needs.
        assert!((yes.w - ButtonId::ClearConfirm.width()).abs() < 0.01);
    }

    #[test]
    fn arrow_clicks_step_left_and_right() {
        for (w, h, dpi) in SIZES {
            let client = RectF::new(0.0, 0.0, w, h);
            let widgets = layout_page(
                PageId::GameSettings,
                client,
                dpi,
                &model(PageId::GameSettings),
            );
            let u = unit(client, dpi);
            let row = find(&widgets, WidgetId::Setting("frame_rate")).rect;
            let value = arrow_value_rect(row, u);
            assert!(row.contains(&value), "{value:?} outside {row:?}");
            assert!(value.w < row.w * 0.6 && value.w > 0.0, "{value:?}");
            assert!((row.right() - value.right()) < 20.0 * u, "at the right");
            let y = value.y + value.h / 2.0;
            let _ = y;
            assert_eq!(arrow_step_at(row, u, value.x + 1.0), -1, "on ◀");
            assert_eq!(arrow_step_at(row, u, value.x + value.w * 0.4), -1);
            assert_eq!(arrow_step_at(row, u, value.x + value.w * 0.6), 1);
            assert_eq!(arrow_step_at(row, u, value.right() - 1.0), 1, "on ▶");
            // On the label: the next value.
            assert_eq!(arrow_step_at(row, u, row.x + 2.0), 1);
        }
    }

    #[test]
    fn a_long_settings_list_scrolls_instead_of_overflowing() {
        // The Game settings page now holds its seven rows in full (the
        // test above); a list box that cannot (the System box, Task 12's
        // window) shows the rows that fit and says it must scroll.
        let client = RectF::new(0.0, 0.0, 800.0, 520.0);
        let content = content_rect(client);
        let u = unit(client, 144.0);
        let many: Vec<Row> = (0..60)
            .map(|i| Row::new("Setting", format!("{i}"), Tone::Body))
            .collect();
        let list = info_list(WidgetId::System, "System", &many, content, u);
        let WidgetKind::InfoList(info) = &list.kind else {
            panic!("{list:?}")
        };
        assert!(info.scroll_needed);
        assert!(info.visible > 0 && info.visible < 60);
        assert!(content.contains(&list.rect));
    }

    #[test]
    fn play_page_matches_reference_order() {
        for (w, h, dpi) in SIZES {
            let client = RectF::new(0.0, 0.0, w, h);
            let widgets = layout_page(PageId::Play, client, dpi, &model(PageId::Play));
            let notice = find(&widgets, WidgetId::Notice).rect;
            let play = find(&widgets, WidgetId::Play).rect;
            let status = find(&widgets, WidgetId::Status).rect;
            let card = find(&widgets, WidgetId::LastSession).rect;
            let system = find(&widgets, WidgetId::System).rect;
            // The notice on top, over both sides.
            assert!(notice.bottom() <= play.y && notice.bottom() <= system.y);
            // Left side: Play, then its status line, then Last session.
            assert!(play.bottom() <= status.y, "{play:?} {status:?}");
            assert!(status.bottom() <= card.y, "{status:?} {card:?}");
            assert!((play.x - status.x).abs() < 0.5 && (play.x - card.x).abs() < 0.5);
            // Right side: System, level with Play.
            assert!(play.right() <= system.x, "{play:?} {system:?}");
            assert!((system.y - play.y).abs() < 0.5);
            // The Play side is the wider one (1.15 : 1).
            assert!(play.w > system.w);
        }

        // Without test switches the notice is gone and Play moves up.
        let client = RectF::new(0.0, 0.0, 1080.0, 604.0);
        let mut quiet = model(PageId::Play);
        quiet.notice = None;
        let widgets = layout_page(PageId::Play, client, 96.0, &quiet);
        assert!(widgets.iter().all(|w| w.id != WidgetId::Notice));
        assert!((find(&widgets, WidgetId::Play).rect.y - content_rect(client).y).abs() < 0.5);
    }
}
