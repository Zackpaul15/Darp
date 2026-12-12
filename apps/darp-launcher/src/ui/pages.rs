//! Where everything goes: the left column and each page, for a window size and
//! DPI. Pure (no Direct2D types), so it is tested here.

use super::theme::{self as t, CLIENT_HEIGHT, CLIENT_WIDTH, MIN_HEIGHT, MIN_WIDTH};
use super::widgets::{InfoList, TextStyle, Widget, WidgetId, WidgetKind};
use super::{CardContent, Model, PageId, RectF, Row, session_card};

/// Device pixels per reference unit (`theme`) for a client area of `client`
/// device pixels at `dpi`.
///
/// Between the minimum size and the 1080×604 reference (in DIPs) everything
/// keeps its reference size and only the free space changes. Above the
/// reference it grows with the window, up to 1.5 times; below the minimum
/// (a DPI change can briefly leave a window there) it shrinks with it.
pub fn unit(client: RectF, dpi: f32) -> f32 {
    let scale = dpi / 96.0;
    let (w, h) = (client.w / scale, client.h / scale);
    let (ref_w, ref_h) = (CLIENT_WIDTH as f32, CLIENT_HEIGHT as f32);
    let (min_w, min_h) = (MIN_WIDTH as f32, MIN_HEIGHT as f32);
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
        PageId::GameSettings => out.push(list_page(page, content, u, &model.quick)),
        PageId::Tools => out.push(list_page(page, content, u, &model.tools)),
        PageId::Setup => out.push(list_page(page, content, u, &model.setup)),
    }
    for w in &mut out {
        w.focused = model.focus == Some(w.id);
        w.hover = model
            .hover
            .iter()
            .find(|(id, _)| *id == w.id)
            .map_or(0.0, |&(_, amount)| amount);
    }
    out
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
    let card = session_card(model.last_session.as_ref());
    let card_y = status.bottom() + t::GAP * u;
    let card_h = card_height(&card, u)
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

/// A page other than Play: its list in a box at the top of the content area.
fn list_page(page: PageId, content: RectF, u: f32, rows: &[Row]) -> Widget {
    let max_w = match page {
        PageId::GameSettings => t::SETTINGS_MAX_W,
        _ => t::LIST_MAX_W,
    };
    let area = RectF::new(content.x, content.y, content.w.min(max_w * u), content.h);
    info_list(WidgetId::List(page), page.label(), rows, area, u)
}

/// A card's buttons, in a row under its lines; those the card is too small
/// to hold are left out.
fn card_buttons(card: &CardContent, rect: RectF, u: f32) -> Vec<Widget> {
    let y = rect.y
        + u * (t::CARD_PAD_Y
            + t::CARD_TITLE_H
            + t::CARD_TITLE_GAP
            + card.lines.len() as f32 * t::CARD_LINE_H
            + t::CHIP_GAP);
    let (w, h) = (t::CHIP_W * u, t::CHIP_H * u);
    let mut x = rect.x + t::CARD_PAD_X * u;
    let mut out = Vec::new();
    for &button in &card.buttons {
        let chip = RectF::new(x, y, w, h);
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

/// The height a card needs for its title, lines and buttons.
pub fn card_height(card: &CardContent, u: f32) -> f32 {
    let buttons = if card.buttons.is_empty() {
        0.0
    } else {
        t::CHIP_GAP + t::CHIP_H
    };
    u * (2.0 * t::CARD_PAD_Y
        + t::CARD_TITLE_H
        + t::CARD_TITLE_GAP
        + card.lines.len() as f32 * t::CARD_LINE_H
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
    use crate::ui::widgets::{WidgetId, WidgetKind};
    use crate::ui::{Row, Tone};
    use std::path::PathBuf;
    use std::time::Duration;

    fn rows(labels: &[&str]) -> Vec<Row> {
        labels
            .iter()
            .map(|l| Row::new(l, "Some value here", Tone::Body))
            .collect()
    }

    /// The fullest Play page: a notice, a bad last session (two lines and
    /// buttons), six System rows; and rows on every other page.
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
                log: None,
                backup: Some("Backup FAILED: disk full".to_owned()),
            }),
            quick: rows(&[
                "Resolution",
                "Frame-rate cap",
                "Upscaler",
                "Upscaler mode",
                "Sharpening",
                "Frame generation",
                "HDR",
            ]),
            tools: rows(&[
                "Back up saves",
                "View saves",
                "Open logs",
                "Zip logs",
                "F11 pictures",
                "FSR folder",
                "Clear cache",
                "Check updates",
            ]),
            setup: rows(&["Game folder", "Console preset", "Controls"]),
            running: false,
            page,
            focus: None,
            hover: Vec::new(),
        }
    }

    fn find(widgets: &[Widget], id: WidgetId) -> &Widget {
        widgets
            .iter()
            .find(|w| w.id == id)
            .unwrap_or_else(|| panic!("no {id:?} in {widgets:#?}"))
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
        // The real 150 % minimum (1200×780) and the smaller worst case.
        for (width, height, dpi) in [(1200.0, 780.0, 144.0), (800.0, 520.0, 144.0)] {
            let client = RectF::new(0.0, 0.0, width, height);
            let content = content_rect(client);
            let column = column_rect(client);
            assert!(column.right() <= content.x);
            for page in PageId::ALL {
                let widgets = layout_page(page, client, dpi, &model(page));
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
            }
            let settings = layout_page(
                PageId::GameSettings,
                client,
                dpi,
                &model(PageId::GameSettings),
            );
            assert!(
                settings
                    .iter()
                    .any(|w| w.id == WidgetId::List(PageId::GameSettings)),
                "the Game settings page has its settings list"
            );
        }
    }

    #[test]
    fn a_long_settings_list_scrolls_instead_of_overflowing() {
        let client = RectF::new(0.0, 0.0, 800.0, 520.0);
        let mut m = model(PageId::GameSettings);
        m.quick = (0..60)
            .map(|i| Row::new("Setting", format!("{i}"), Tone::Body))
            .collect();
        let widgets = layout_page(PageId::GameSettings, client, 144.0, &m);
        let list = find(&widgets, WidgetId::List(PageId::GameSettings));
        let WidgetKind::InfoList(info) = &list.kind else {
            panic!("{list:?}")
        };
        assert!(info.scroll_needed);
        assert!(info.visible > 0 && info.visible < 60);
        assert!(content_rect(client).contains(&list.rect));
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
