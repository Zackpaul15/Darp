//! The agreed look in numbers: colours, the window's sizes, and the reference
//! measurements the pages are laid out with (T2-UX-003 third pass, Global
//! Constraints; `ops\docs\work\T2-UX-003-design-reference.html`).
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

/// Background diagonal: top left, middle (45 %), bottom right.
pub const BG_START: u32 = 0x2a1257;
pub const BG_MID: u32 = 0x170a35;
pub const BG_END: u32 = 0x0b0618;

pub const GLASS_FILL: Rgba = rgba(0xffffff, 0.05);
pub const GLASS_BORDER: Rgba = rgba(0xa855f7, 0.28);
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
/// The DARP title's glow: a pink and a violet pass.
pub const TITLE_GLOW_NEAR: (f32, Rgba) = (6.0, rgba(0xff3fa4, 0.75));
pub const TITLE_GLOW_FAR: (f32, Rgba) = (15.0, rgba(0xa855f7, 0.65));

pub const ACCENT: Rgba = rgb(0xc084fc);
pub const BODY: Rgba = rgb(0xf5f3ff);
pub const MUTED: Rgba = rgb(0xa9a3b8);
pub const GOOD: Rgba = rgb(0x4ade80);
pub const WARN: Rgba = rgb(0xfbbf24);
pub const BAD: Rgba = rgb(0xf87171);

/// Left column: `rgba(10,5,22,.55)` with a violet line on its right.
pub const COLUMN_FILL: Rgba = rgba(0x0a0516, 0.55);
pub const COLUMN_EDGE: Rgba = rgba(0xa855f7, 0.25);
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

pub const TITLE_SIZE: f32 = 40.0;
pub const TITLE_H: f32 = 48.0;
pub const VERSION_SIZE: f32 = 12.0;
pub const VERSION_H: f32 = 16.0;
pub const VERSION_GAP: f32 = 2.0;
/// Between the version and the first tab.
pub const NAV_GAP: f32 = 18.0;
pub const TAB_SIZE: f32 = 14.0;
pub const TAB_H: f32 = 36.0;
pub const TAB_GAP: f32 = 4.0;
pub const TAB_RADIUS: f32 = 9.0;

pub const NOTICE_SIZE: f32 = 11.5;
pub const NOTICE_H: f32 = 24.0;
pub const GAP: f32 = 12.0;
pub const COLUMN_GAP: f32 = 14.0;
/// The Play side's share against the System side's 1.0.
pub const PLAY_SIDE_FLEX: f32 = 1.15;
pub const PLAY_SIZE: f32 = 34.0;
pub const PLAY_H: f32 = 64.0;
pub const STATUS_SIZE: f32 = 12.0;
pub const STATUS_H: f32 = 18.0;
pub const STATUS_GAP: f32 = 6.0;

pub const CARD_PAD_X: f32 = 15.0;
pub const CARD_PAD_Y: f32 = 12.0;
pub const CARD_TITLE_SIZE: f32 = 10.5;
pub const CARD_TITLE_H: f32 = 14.0;
pub const CARD_TITLE_GAP: f32 = 6.0;
pub const CARD_TEXT_SIZE: f32 = 12.5;
pub const CARD_LINE_H: f32 = 19.5;
pub const CHIP_SIZE: f32 = 12.0;
pub const CHIP_H: f32 = 24.0;
pub const CHIP_GAP: f32 = 8.0;

pub const ROW_LABEL_SIZE: f32 = 10.5;
pub const ROW_VALUE_SIZE: f32 = 13.0;
pub const ROW_H: f32 = 31.0;
/// Widest the Tools and Setup lists grow.
pub const LIST_MAX_W: f32 = 620.0;
/// Widest the Game settings list grows.
pub const SETTINGS_MAX_W: f32 = 520.0;
