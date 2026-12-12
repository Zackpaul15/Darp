//! The agreed look in numbers: colours, the window's sizes, and the reference
//! measurements the pages are laid out with (T2-UX-003 third pass, Global
//! Constraints; `ops\docs\work\T2-UX-003-design-reference.html`; the owner's
//! changes of 2026-12-12, rulings R31–R35: the background picture and its
//! tint, the glass boxes, the drawn DARP and PLAY, Squada One).
//!
//! Measurements are in reference units: pixels of the 1080×604 reference at
//! 100 % scaling. `pages::unit` turns one unit into device pixels for the
//! current size and DPI.

/// Client width at 96 DPI (DIPs).
pub const CLIENT_WIDTH: i32 = 1080;
/// Client height at 96 DPI (DIPs).
pub const CLIENT_HEIGHT: i32 = 604;
/// Smallest client width at 96 DIPs.
pub const MIN_WIDTH: i32 = 800;
/// Smallest client height at 96 DIPs.
pub const MIN_HEIGHT: i32 = 520;

/// A colour with straight (not premultiplied) alpha, each part 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    /// This colour at `alpha` times its opacity.
    pub const fn fade(self, alpha: f32) -> Self {
        Self {
            a: self.a * alpha,
            ..self
        }
    }
}

/// An opaque colour from `0xRRGGBB`.
pub const fn rgb(hex: u32) -> Rgba {
    rgba(hex, 1.0)
}

/// A colour from `0xRRGGBB` and an alpha.
pub const fn rgba(hex: u32, a: f32) -> Rgba {
    Rgba {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a,
    }
}

/// The title bar (`DWMWA_CAPTION_COLOR`), as a `COLORREF` (0x00BBGGRR) of `#170a35`.
pub const CAPTION_COLORREF: u32 = 0x0035_0A17;
/// The title bar's border (`#6D28D9`) and text (`#C084FC`), as `COLORREF`s.
pub const BORDER_COLORREF: u32 = 0x00D9_286D;
pub const TITLE_TEXT_COLORREF: u32 = 0x00FC_84C0;

/// Background diagonal: top left, middle (45 %), bottom right.
pub const BG_START: u32 = 0x2a1257;
pub const BG_MID: u32 = 0x170a35;
pub const BG_END: u32 = 0x0b0618;

/// Glass boxes over the picture (R33): `rgba(20,8,42,.62)`, a 1 px
/// `rgba(255,255,255,.14)` border.
pub const GLASS_FILL: Rgba = rgba(0x14082a, 0.62);
pub const GLASS_BORDER: Rgba = rgba(0xffffff, 0.14);
pub const GLASS_RADIUS: f32 = 14.0;
/// The glass panels' soft shadow: `0 10px 40px rgba(0,0,0,.35)`.
pub const GLASS_SHADOW: Rgba = rgba(0x000000, 0.35);
pub const GLASS_SHADOW_SIGMA: f32 = 20.0;
pub const GLASS_SHADOW_DROP: f32 = 10.0;

pub const PLAY_FROM: Rgba = rgb(0x7c3aed);
pub const PLAY_TO: Rgba = rgb(0xdb2777);
pub const PLAY_BORDER: Rgba = rgba(0xf0abfc, 0.85);
/// The Play button's soft outer glow: a close and a wide pass.
pub const PLAY_GLOW_NEAR: (f32, Rgba) = (11.0, rgba(0xd946ef, 0.45));
pub const PLAY_GLOW_FAR: (f32, Rgba) = (28.0, rgba(0x7c3aed, 0.35));

/// The tint over the picture (R33, "medium"): `#0E061F` at these alphas
/// across the window, left to right (position 0..=1, alpha).
pub const TINT: u32 = 0x0e061f;
pub const TINT_STOPS: [(f32, f32); 3] = [(0.0, 0.60), (0.30, 0.35), (1.0, 0.245)];

/// The fill of the drawn DARP and PLAY letters.
pub const LOGO_FILL: Rgba = rgb(0xffffff);
/// A dark copy one pixel under light text over the picture (status line,
/// version).
pub const TEXT_SHADOW: Rgba = rgba(0x000000, 0.7);

pub const ACCENT: Rgba = rgb(0xc084fc);
pub const BODY: Rgba = rgb(0xf5f3ff);
pub const MUTED: Rgba = rgb(0xa9a3b8);
pub const GOOD: Rgba = rgb(0x4ade80);
pub const WARN: Rgba = rgb(0xfbbf24);
pub const BAD: Rgba = rgb(0xf87171);

/// Left column: an extra `#0E061F` at .35 over the tint (R33), with a faint
/// line on its right (`rgba(255,255,255,.08)`, as in the approved mockup).
pub const COLUMN_FILL: Rgba = rgba(TINT, 0.35);
pub const COLUMN_EDGE: Rgba = rgba(0xffffff, 0.08);
pub const TAB_ON_FILL: Rgba = rgba(0xa855f7, 0.22);
pub const TAB_ON_EDGE: Rgba = rgba(0xd8b4fe, 0.4);
/// Opacity of a tab that is not selected.
pub const TAB_OFF_ALPHA: f32 = 0.75;

/// Test-switch notice: amber pill.
pub const NOTICE_FILL: Rgba = rgba(0xf59e0b, 0.14);
pub const NOTICE_EDGE: Rgba = rgba(0xf59e0b, 0.5);

/// Small buttons inside a card (Open log, Zip logs).
pub const CHIP_FILL: Rgba = rgba(0x140a28, 0.55);
pub const CHIP_EDGE: Rgba = rgba(0xffffff, 0.14);
/// Mouse hover (feature A): a light sheen over a button, Play or the
/// selected tab, and part of the selected tab's fill on another tab; both
/// fade in and out over `focus::HOVER_MS`.
pub const HOVER_SHEEN: Rgba = rgba(0xffffff, 0.08);
pub const TAB_HOVER: f32 = 0.55;
/// The keyboard and controller focus ring: `ACCENT`, this many device
/// pixels wide, this many units outside the widget.
pub const FOCUS_WIDTH: f32 = 2.0;
pub const FOCUS_GAP: f32 = 3.0;
/// Lines between list rows.
pub const ROW_LINE: Rgba = rgba(0xffffff, 0.07);

// ── Reference measurements (units) ─────────────────────────────────────────

/// Left column width, as a share of the client width.
pub const COLUMN_SHARE: f32 = 0.22;
/// Content area: left edge, right margin, top and bottom margins, as shares.
pub const CONTENT_LEFT: f32 = 0.25;
pub const CONTENT_RIGHT: f32 = 0.03;
pub const CONTENT_TOP: f32 = 0.05;

/// Left column padding: sides and top as shares of the client width (the
/// reference's `padding: 4% 2.2%`), the top at most this share of the height.
pub const COLUMN_PAD_X: f32 = 0.022;
pub const COLUMN_PAD_TOP: f32 = 0.04;
pub const COLUMN_PAD_TOP_MAX: f32 = 0.07;

/// DARP's size in the display face, used only if the drawn letters cannot be
/// made.
pub const TITLE_SIZE: f32 = 40.0;
/// DARP's box: the drawn letters with their outline and shadow fill its
/// height (cap height about a third less), as in the approved mockup.
pub const TITLE_H: f32 = 42.0;
pub const VERSION_SIZE: f32 = 12.0;
pub const VERSION_H: f32 = 16.0;
pub const VERSION_GAP: f32 = 6.0;
/// Between the version and the first tab.
pub const NAV_GAP: f32 = 18.0;
pub const TAB_SIZE: f32 = 15.0;
pub const TAB_H: f32 = 36.0;
pub const TAB_GAP: f32 = 4.0;
pub const TAB_RADIUS: f32 = 9.0;

pub const NOTICE_SIZE: f32 = 11.5;
/// "Test switch on:" in the display face.
pub const NOTICE_TITLE_SIZE: f32 = 13.0;
pub const NOTICE_H: f32 = 24.0;
pub const GAP: f32 = 12.0;
pub const COLUMN_GAP: f32 = 14.0;
/// The Play side's share against the System side's 1.0.
pub const PLAY_SIDE_FLEX: f32 = 1.15;
/// PLAY's size in the display face, used only if the drawn letters cannot be
/// made.
pub const PLAY_SIZE: f32 = 34.0;
pub const PLAY_H: f32 = 64.0;
/// The drawn PLAY letters' box (outline and shadow included), centred in
/// the button: as in the approved mockup, about half the button's height.
pub const PLAY_LETTERS_H: f32 = 31.0;
pub const STATUS_SIZE: f32 = 12.0;
pub const STATUS_H: f32 = 18.0;
pub const STATUS_GAP: f32 = 6.0;

pub const CARD_PAD_X: f32 = 15.0;
pub const CARD_PAD_Y: f32 = 12.0;
pub const CARD_TITLE_SIZE: f32 = 12.0;
/// Letter spacing of box headings, in em (the mockup's 1 px at 12 px).
pub const CARD_TITLE_SPACING: f32 = 0.08;
pub const CARD_TITLE_H: f32 = 14.0;
pub const CARD_TITLE_GAP: f32 = 6.0;
pub const CARD_TEXT_SIZE: f32 = 12.5;
pub const CARD_LINE_H: f32 = 19.5;
pub const CHIP_SIZE: f32 = 12.0;
pub const CHIP_H: f32 = 24.0;
/// A small button's width: its label at `CHIP_SIZE` and 10 units each side
/// (`chip_labels_fit_their_width` measures every label).
pub const CHIP_W: f32 = 60.0;
pub const CHIP_GAP: f32 = 8.0;

pub const ROW_LABEL_SIZE: f32 = 11.5;
/// Letter spacing of row labels, in em.
pub const ROW_LABEL_SPACING: f32 = 0.08;
pub const ROW_VALUE_SIZE: f32 = 13.0;
pub const ROW_H: f32 = 31.0;
/// Widest the Tools and Setup lists grow.
pub const LIST_MAX_W: f32 = 620.0;
/// Widest the Game settings list grows.
pub const SETTINGS_MAX_W: f32 = 520.0;

// ── Game settings, Tools and Setup rows (Task 11) ──────────────────────────

/// A row's highlight under the mouse (the reference's `.sel.hot`).
pub const ROW_HOT: Rgba = rgba(0xa855f7, 0.16);
/// The pressed look over a button, a row, a tab or Play (feature A).
pub const PRESS_SHADE: Rgba = rgba(0x000000, 0.22);
/// A row's corners, and how far its highlight reaches past its text.
pub const ROW_RADIUS: f32 = 6.0;
pub const ROW_INSET: f32 = 6.0;
/// ◀ ▶: the arrows' size and opacity, and the width of the value between
/// them (at most this share of the row).
pub const ARROW_SIZE: f32 = 7.0;
pub const ARROW_ALPHA: f32 = 0.55;
pub const ARROW_VALUE_W: f32 = 190.0;
pub const ARROW_VALUE_SHARE: f32 = 0.5;
/// A note under a row: its size, its line's height, how far it sits up into
/// the row, and what it adds to the row's height.
pub const NOTE_SIZE: f32 = 11.0;
pub const NOTE_H: f32 = 16.0;
pub const NOTE_LIFT: f32 = 6.0;
pub const NOTE_EXTRA: f32 = 12.0;
/// Tools rows: the icons' colour (`#d8b4fe`) and size, the label's size,
/// and the note's opacity.
pub const TOOL_ICON: Rgba = rgb(0xd8b4fe);
pub const TOOL_ICON_SIZE: f32 = 16.0;
pub const TOOL_LABEL_SIZE: f32 = 13.0;
pub const TOOL_NOTE_ALPHA: f32 = 0.6;
/// A Setup path row's folder or file name.
pub const PATH_VALUE_SIZE: f32 = 12.0;
/// The line under the Game settings box, and a page's message.
pub const CAPTION_SIZE: f32 = 12.0;
pub const CAPTION_H: f32 = 18.0;
pub const MESSAGE_SIZE: f32 = 12.5;
pub const MESSAGE_H: f32 = 20.0;
/// Gaps above the caption and the message.
pub const CAPTION_GAP: f32 = 8.0;
pub const MESSAGE_GAP: f32 = 6.0;

// ── All graphics settings window (Task 12) ─────────────────────────────────

/// Client size at 96 DPI (DIPs), and its smallest.
pub const GFX_WIDTH: i32 = 900;
pub const GFX_HEIGHT: i32 = 600;
pub const GFX_MIN_WIDTH: i32 = 700;
pub const GFX_MIN_HEIGHT: i32 = 480;
/// Padding (`3.5% 4%` of the reference) and the gap between its two sides,
/// as shares of the client size; the list's side against the description's
/// (`flex: 1.1` and `.9`).
pub const GFX_PAD_X: f32 = 0.04;
pub const GFX_PAD_Y: f32 = 0.035;
pub const GFX_SIDE_GAP: f32 = 0.04;
pub const GFX_LIST_FLEX: f32 = 1.1;
pub const GFX_ABOUT_FLEX: f32 = 0.9;
/// GRAPHICS SETTINGS, and the line under it.
pub const GFX_TITLE_SIZE: f32 = 28.0;
pub const GFX_TITLE_H: f32 = 34.0;
pub const GFX_SUBTITLE_H: f32 = 18.0;
pub const GFX_SUBTITLE_GAP: f32 = 6.0;
/// The list box's padding above and below its rows, and a group heading's
/// height (its gap above included).
pub const GFX_LIST_PAD_Y: f32 = 8.0;
pub const GFX_HEADING_H: f32 = 28.0;
/// The scroll bar: its width, and its gap from the rows.
pub const SCROLL_W: f32 = 4.0;
pub const SCROLL_GAP: f32 = 6.0;
pub const SCROLL_TRACK: Rgba = rgba(0xffffff, 0.06);
pub const SCROLL_THUMB: Rgba = rgba(0xd8b4fe, 0.45);
/// The description box: at most this tall; its text's size, and the gap
/// under it.
pub const ABOUT_MAX_H: f32 = 230.0;
pub const ABOUT_SIZE: f32 = 13.0;
pub const ABOUT_GAP: f32 = 8.0;
/// The window's buttons: their height, and Save's label size.
pub const GFX_BUTTON_H: f32 = 30.0;
pub const SAVE_SIZE: f32 = 16.0;
/// A wrapped message's box: three lines.
pub const GFX_MESSAGE_H: f32 = 54.0;
