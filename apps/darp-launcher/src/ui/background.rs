//! The window's background: the diagonal purple gradient, a darker vignette
//! at the edges and a faint grain, computed once per window size into pixels
//! that `d2d` turns into one bitmap (the reference's `linear-gradient(150deg,
//! #2a1257 0%, #170a35 45%, #0b0618 100%)`, `radial-gradient(ellipse at 50%
//! 40%, transparent 50%, rgba(0,0,0,.55) 100%)` and grain).

use super::theme::{BG_END, BG_MID, BG_START};

/// How dark the vignette gets at its edge.
const VIGNETTE: f32 = 0.55;
/// Grain strength in 8-bit levels, either way.
const GRAIN: f32 = 3.0;

/// The background of a `w`×`h` pixel client area: opaque BGRA, rows top
/// down, `w * 4` bytes each.
pub fn pixels(w: u32, h: u32) -> Vec<u8> {
    let (wf, hf) = (w as f32, h as f32);
    let stops = [(0.0, BG_START), (0.45, BG_MID), (1.0, BG_END)].map(|(at, hex)| {
        (
            at,
            [(hex >> 16) & 0xff, (hex >> 8) & 0xff, hex & 0xff].map(|c| c as f32),
        )
    });
    // CSS 150deg: the line runs down and a little right; its length covers
    // the corners.
    let (dx, dy) = (150f32.to_radians().sin(), -150f32.to_radians().cos());
    let length = (wf * dx).abs() + (hf * dy).abs();
    // The vignette ellipse at (50 %, 40 %), sized to reach the farthest corner
    // (the bottom ones) with the closest sides' proportions.
    let (cx, cy) = (wf * 0.5, hf * 0.4);
    let reach = (1.0f32 + (0.6f32 / 0.4).powi(2)).sqrt();
    let (rx, ry) = ((wf * 0.5 * reach).max(1.0), (hf * 0.4 * reach).max(1.0));

    let mut out = vec![0u8; w as usize * h as usize * 4];
    for (i, px) in out.chunks_exact_mut(4).enumerate() {
        let (x, y) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
        let at = (((x - wf / 2.0) * dx + (y - hf / 2.0) * dy) / length + 0.5).clamp(0.0, 1.0);
        let (a, b) = if at <= stops[1].0 {
            (stops[0], stops[1])
        } else {
            (stops[1], stops[2])
        };
        let f = (at - a.0) / (b.0 - a.0);
        let d = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
        let shade = 1.0 - VIGNETTE * ((d - 0.5) / 0.5).clamp(0.0, 1.0);
        let grain = GRAIN * noise(i as u32 % w, i as u32 / w);
        let rgb = [0, 1, 2].map(|c| {
            let v = a.1[c] + (b.1[c] - a.1[c]) * f;
            (v * shade + grain).round().clamp(0.0, 255.0) as u8
        });
        px.copy_from_slice(&[rgb[2], rgb[1], rgb[0], 255]);
    }
    out
}

/// Repeatable noise in -1..=1 for a pixel.
fn noise(x: u32, y: u32) -> f32 {
    let mut n = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    n ^= n >> 15;
    n = n.wrapping_mul(0x2C1B_3C6D);
    n ^= n >> 12;
    n = n.wrapping_mul(0x297A_2D39);
    n ^= n >> 15;
    (n & 0xffff) as f32 / 32767.5 - 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(px: &[u8], w: u32, x: u32, y: u32) -> [i32; 3] {
        let i = ((y * w + x) * 4) as usize;
        [px[i + 2], px[i + 1], px[i]].map(i32::from)
    }

    #[test]
    fn gradient_runs_light_to_dark_with_darker_edges_and_faint_grain() {
        let (w, h) = (216, 120);
        let px = pixels(w, h);
        assert_eq!(px.len(), (w * h * 4) as usize);
        assert!(px.chunks_exact(4).all(|p| p[3] == 255), "opaque");
        let sum = |c: [i32; 3]| c.iter().sum::<i32>();
        // Top left is the gradient's royal purple end, bottom right its near
        // black end.
        let top_left = at(&px, w, 0, 0);
        let bottom_right = at(&px, w, w - 1, h - 1);
        assert!(
            sum(top_left) > sum(bottom_right) + 40,
            "{top_left:?} {bottom_right:?}"
        );
        assert!(top_left[2] > top_left[1], "purple: {top_left:?}");
        // Inside the vignette's clear middle the colour is the gradient's own
        // (with grain at most a few levels either way).
        let middle = at(&px, w, w / 2, (h as f32 * 0.4) as u32);
        let mid_stop = [0x17, 0x0a, 0x35];
        for c in 0..3 {
            assert!((middle[c] - mid_stop[c]).abs() <= 12, "{middle:?}");
        }
        // The same row gets darker towards the side edge.
        let y = (h as f32 * 0.4) as u32;
        assert!(sum(at(&px, w, w - 1, y)) < sum(at(&px, w, w * 3 / 4, y)));
        // Grain: neighbours differ, but only a little.
        let row: Vec<[i32; 3]> = (100..110).map(|x| at(&px, w, x, 60)).collect();
        assert!(row.windows(2).any(|p| p[0] != p[1]));
        assert!(
            row.windows(2)
                .all(|p| (sum(p[0]) - sum(p[1])).abs() <= 3 * 7)
        );
        assert!(pixels(0, 0).is_empty());
    }
}
