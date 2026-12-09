//! The compact (`Mini` / `Size::Small`) performance card: one line inside the exact same
//! Royal Purple dark-glass rounded card chrome as `Medium` and `Full`.

use super::super::panels::{self, Part};
use super::canvas::{Align, Canvas};
use super::paint::{
    CARD_BG, CARD_BORDER, CARD_GLOW, P_ACCENT, P_FPS_TAG, P_GREEN, P_LABEL, P_WHITE, Snapshot,
    glass_alpha,
};

/// The reference's height: layouts are drawn for a screen of this many pixels and scaled to the
/// screen's own.
const REF_H: f32 = 941.0;

/// Reference units to pixels for a screen `height` high.
pub(super) fn scale(height: u32) -> f32 {
    (height as f32 / REF_H).max(0.5)
}

/// Paints the compact `Mini` Royal Purple dark-glass card.
pub(super) fn paint(s: &Snapshot, height: u32) -> Canvas {
    let k = scale(height) * panels::scale();
    let fps_txt = if s.fps > 0.0 {
        format!("{:.0}", s.fps)
    } else {
        "-".into()
    };
    let mut parts: Vec<(String, i32, [u8; 3])> = vec![
        (fps_txt, 600, P_WHITE),
        ("FPS".into(), 600, P_FPS_TAG),
    ];
    if s.generation.0 > 1 {
        parts.push((format!("[{:.0}]", s.screen_fps), 600, P_GREEN));
    }
    if panels::shows(Part::SmallDetail) {
        let ms_txt = if s.frame_ms > 0.0 {
            format!("{:.1}", s.frame_ms)
        } else {
            "-".into()
        };
        parts.push((ms_txt, 600, P_WHITE));
        parts.push(("ms".into(), 400, P_LABEL));
        if s.counted {
            parts.push(("1%".into(), 400, P_LABEL));
            parts.push((format!("{:.0}", s.low1_fps), 600, P_ACCENT));
        }
    }
    let size = 13.0;
    let pad_x = 10.0;
    let card_h = 27.0;
    let gaps: Vec<f32> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i == 0 {
                0.0
            } else if i == 1 {
                4.0
            } else if p.0.starts_with('[') {
                5.0
            } else if p.1 == 600 && parts[i - 1].0 != "1%" {
                11.0
            } else {
                4.0
            }
        })
        .collect();

    // Measure into a scratch canvas first so we know exact card width before drawing rounded chrome.
    let h = (card_h * k).ceil() as u32;
    let mut scratch = Canvas::new((1400.0 * k).ceil() as u32, h);
    scratch.k = k;
    let mut x = pad_x;
    for (i, (t, weight, colour)) in parts.iter().enumerate() {
        x += gaps[i];
        let (drawn, lift) = if *weight >= 600 {
            (size * super::canvas::FIGURES, 1.4)
        } else {
            (size, 0.0)
        };
        let mid = card_h * 0.5 - lift;
        x += scratch.text(
            x * k,
            (mid - drawn * 0.60) * k,
            size * k,
            *weight,
            *colour,
            1.0,
            Align::Left,
            t,
        ) / k;
    }

    let card_w = (x + pad_x).min(1400.0);
    let w = (card_w * k).ceil() as u32;
    let mut out = Canvas::new(w, h);
    out.k = k;

    // Unified Royal Purple dark-glass card chrome (identical to Medium & Full)
    let radius = 5.5;
    let body_a = glass_alpha(panels::opacity());
    out.fill_rounded_rect(0.0, 0.0, card_w * k, card_h * k, radius * k, CARD_BG, body_a);
    out.stroke_rounded_rect(
        1.0 * k,
        1.0 * k,
        (card_w - 2.0) * k,
        (card_h - 2.0) * k,
        (radius - 1.0).max(1.0) * k,
        (1.5 * k).max(1.0),
        CARD_GLOW,
        0.28,
    );
    out.stroke_rounded_rect(
        0.0,
        0.0,
        card_w * k,
        card_h * k,
        radius * k,
        (1.3 * k).max(1.0),
        CARD_BORDER,
        0.92,
    );

    // Draw the measured text cleanly onto the Royal Purple card
    let mut x = pad_x;
    for (i, (t, weight, colour)) in parts.iter().enumerate() {
        x += gaps[i];
        let (drawn, lift) = if *weight >= 600 {
            (size * super::canvas::FIGURES, 1.4)
        } else {
            (size, 0.0)
        };
        let mid = card_h * 0.5 - lift;
        x += out.text(
            x * k,
            (mid - drawn * 0.60) * k,
            size * k,
            *weight,
            *colour,
            1.0,
            Align::Left,
            t,
        ) / k;
    }
    out
}
