//! Royal Purple dark-glass card renderer for `Medium` (2 cards) and `Full` (4 cards),
//! sharing the exact same card chrome, palette, and typography as `small.rs` (`Mini`).

use super::super::panels;
use super::canvas::{Align, Canvas};
use super::paint::{
    BADGE_BG, BADGE_BORDER, CARD_BG, CARD_BORDER, CARD_DIVIDER, CARD_GLOW, CARD_HDR, GRAPH_BG,
    P_ACCENT, P_AMBER, P_BAR, P_BAR_CAP, P_FPS_TAG, P_GREEN, P_LABEL, P_PINK, P_TITLE, P_WHITE,
    Snapshot, glass_alpha,
};
use super::small::scale;

/// Reference width of the stacked cards (in 941p reference units).
const CARD_W: f32 = 272.0;
const PAD_X: f32 = 9.5;
const HDR_H: f32 = 19.5;
const ROW_H: f32 = 13.5;
const CARD_GAP: f32 = 6.0;
const RADIUS: f32 = 5.5;
const FONT_TITLE: f32 = 9.5;
const FONT_ROW: f32 = 10.0;

fn gb(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1u32 << 30)
}

fn fmt_size(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GB", gb(bytes))
    } else {
        format!("{} MB", bytes >> 20)
    }
}

/// Draws a Royal Purple rounded dark-glass card with header bar, divider, crisp neon border,
/// and optional glowing emerald status dot. Returns the `y` coordinate (in ref units) where
/// body content starts.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_card(
    c: &mut Canvas,
    k: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    title: &str,
    status_dot: bool,
) -> f32 {
    let body_a = glass_alpha(panels::opacity());
    let hdr_a = (body_a + 0.10).min(0.96);

    // Dark midnight-violet glass fill
    c.fill_rounded_rect(x * k, y * k, w * k, h * k, RADIUS * k, CARD_BG, body_a);
    // Subtle violet header tint across the top strip
    c.fill_rounded_rect(
        (x + 1.0) * k,
        (y + 1.0) * k,
        (w - 2.0) * k,
        (HDR_H - 1.0) * k,
        (RADIUS - 1.0).max(1.0) * k,
        CARD_HDR,
        hdr_a * 0.65,
    );
    // Flatten bottom corners of the header tint strip
    c.fill_rect(
        (x + 1.5) * k,
        (y + HDR_H - 6.0) * k,
        (w - 3.0) * k,
        6.0 * k,
        CARD_HDR,
        hdr_a * 0.45,
    );
    // Header bottom divider
    c.fill_rect(
        (x + 1.0) * k,
        (y + HDR_H) * k,
        (w - 2.0) * k,
        (1.0 * k).max(1.0),
        CARD_DIVIDER,
        0.55,
    );
    // Soft inner purple glow + crisp Royal Purple outer border
    c.stroke_rounded_rect(
        (x + 1.0) * k,
        (y + 1.0) * k,
        (w - 2.0) * k,
        (h - 2.0) * k,
        (RADIUS - 1.0).max(1.0) * k,
        (1.5 * k).max(1.0),
        CARD_GLOW,
        0.28,
    );
    c.stroke_rounded_rect(
        x * k,
        y * k,
        w * k,
        h * k,
        RADIUS * k,
        (1.3 * k).max(1.0),
        CARD_BORDER,
        0.92,
    );

    // Card header title
    c.text(
        (x + PAD_X) * k,
        (y + 4.0) * k,
        FONT_TITLE * k,
        600,
        P_TITLE,
        1.0,
        Align::Left,
        title,
    );

    if status_dot {
        let cx = (x + w - PAD_X - 3.0) * k;
        let cy = (y + HDR_H * 0.5) * k;
        c.fill_circle(cx, cy, 4.5 * k, P_GREEN, 0.25);
        c.fill_circle(cx, cy, 2.4 * k, P_GREEN, 0.95);
    }

    y + HDR_H + 5.0
}

fn draw_kv(
    c: &mut Canvas,
    k: f32,
    y: f32,
    label: &str,
    label_color: [u8; 3],
    value: &str,
    val_color: [u8; 3],
) {
    c.text(
        PAD_X * k,
        y * k,
        FONT_ROW * k,
        400,
        label_color,
        1.0,
        Align::Left,
        label,
    );
    c.text(
        (CARD_W - PAD_X) * k,
        y * k,
        FONT_ROW * k,
        600,
        val_color,
        1.0,
        Align::Right,
        value,
    );
}

fn draw_low_row(c: &mut Canvas, k: f32, y: f32, label: &str, ms: Option<f32>, ms_color: [u8; 3]) {
    c.text(
        PAD_X * k,
        y * k,
        FONT_ROW * k,
        400,
        P_LABEL,
        1.0,
        Align::Left,
        label,
    );
    match ms {
        Some(ms) => {
            let fps_str = format!("{:.0} fps", 1000.0 / ms.max(0.001));
            let ms_str = if ms < 99.95 {
                format!("{ms:.1} ms")
            } else {
                format!("{ms:.0} ms")
            };
            c.text(
                (CARD_W - PAD_X - 68.0) * k,
                y * k,
                FONT_ROW * k,
                600,
                P_ACCENT,
                1.0,
                Align::Right,
                &fps_str,
            );
            c.text(
                (CARD_W - PAD_X) * k,
                y * k,
                FONT_ROW * k,
                600,
                ms_color,
                1.0,
                Align::Right,
                &ms_str,
            );
        }
        None => {
            c.text(
                (CARD_W - PAD_X) * k,
                y * k,
                FONT_ROW * k,
                400,
                P_LABEL,
                0.75,
                Align::Right,
                "--",
            );
        }
    }
}

/// Paints either the 2-card `Medium` HUD or the 4-card `Full` HUD in Royal Purple dark glass.
pub(super) fn paint(s: &Snapshot, full: bool) -> Canvas {
    let k = scale(s.height) * panels::scale();

    // ── Pre-compute each card's height in reference units ───────────────────
    let sys_h = if full {
        HDR_H + 5.0 + 4.0 * ROW_H + 6.0
    } else {
        0.0
    };

    // Frame Telemetry card: badge/graph block (43) + 3 lows + GPU (if present) + RAM + Commit + VRAM (if present)
    let has_gpu_line = !s.gpu_copied_mb.is_nan();
    let has_vram = s.vram.available;
    let telem_rows = 3
        + usize::from(has_gpu_line)
        + 1 // RAM WS
        + usize::from(!full) // Commit shown in Telemetry in Medium (in System card in Full)
        + usize::from(has_vram);
    let telem_h = HDR_H + 6.0 + 43.0 + (telem_rows as f32) * ROW_H + 6.0;

    // Memory Allocation card: segmented bar (16) + pool rows + shared (if >= 512 MB) + host pools (Full) + pipelines (Medium)
    let has_shared = has_vram && s.vram.shared_used >= (1 << 29);
    let has_compiling = s.pipelines_waiting > 0;
    let mem_rows = s.vram.rows.len()
        + usize::from(has_shared)
        + usize::from(full) // Host Pools
        + usize::from(!full) // Pipelines in Medium
        + usize::from(!full && has_compiling);
    let mem_h = if has_vram || !full {
        HDR_H + 6.0 + if has_vram { 16.0 } else { 0.0 } + (mem_rows as f32) * ROW_H + 6.0
    } else {
        0.0
    };

    // Pipeline & Upscale card (Full only)
    let has_res = s.upscaler.is_some();
    let pipe_rows = 4 + usize::from(has_res) + usize::from(has_compiling);
    let pipe_h = if full {
        HDR_H + 5.0 + (pipe_rows as f32) * ROW_H + 6.0
    } else {
        0.0
    };

    let mut total_h = 0.0f32;
    let mut add_card = |h: f32| {
        if h > 0.0 {
            if total_h > 0.0 {
                total_h += CARD_GAP;
            }
            total_h += h;
        }
    };
    add_card(sys_h);
    add_card(telem_h);
    add_card(mem_h);
    add_card(pipe_h);

    let cw = (CARD_W * k).ceil() as u32;
    let ch = (total_h * k).ceil().max(1.0) as u32;
    let mut c = Canvas::new(cw, ch);
    c.k = k;

    let mut cur_y = 0.0f32;

    // ── CARD 01 // DARP SYSTEM (Full only) ──────────────────────────────────
    if full {
        let mut y = draw_card(&mut c, k, 0.0, cur_y, CARD_W, sys_h, "01 // DARP SYSTEM", true);
        let col_mid = CARD_W - PAD_X - 68.0;
        let col_right = CARD_W - PAD_X;

        // Row 1: CPU | RAM WS | Frame ms
        c.text(PAD_X * k, y * k, FONT_ROW * k, 400, P_WHITE, 1.0, Align::Left, &s.cpu);
        c.text(
            col_mid * k,
            y * k,
            FONT_ROW * k,
            600,
            P_ACCENT,
            1.0,
            Align::Right,
            &format!("{:.1} GB", gb(s.ram_ws)),
        );
        let ms_txt = if s.frame_ms > 0.0 {
            format!("{:.1} MS", s.frame_ms)
        } else {
            "-- MS".to_owned()
        };
        c.text(col_right * k, y * k, FONT_ROW * k, 600, P_WHITE, 1.0, Align::Right, &ms_txt);
        y += ROW_H;

        // Row 2: Total RAM | Used % | Commit GB
        let (ram_lbl, ram_pct) = match s.phys_ram {
            Some((avail, total)) if total > 0 => {
                let used_pct = ((total.saturating_sub(avail)) as f64 / total as f64 * 100.0).round();
                (format!("{:.0} GB RAM", gb(total)), format!("{used_pct:.0}%"))
            }
            _ => ("RAM".to_owned(), "--".to_owned()),
        };
        c.text(PAD_X * k, y * k, FONT_ROW * k, 400, P_WHITE, 1.0, Align::Left, &ram_lbl);
        c.text(col_mid * k, y * k, FONT_ROW * k, 600, P_ACCENT, 1.0, Align::Right, &ram_pct);
        c.text(
            col_right * k,
            y * k,
            FONT_ROW * k,
            600,
            P_WHITE,
            1.0,
            Align::Right,
            &format!("{:.1} GB", gb(s.ram_commit)),
        );
        y += ROW_H;

        // Row 3: GPU | GPU % | VRAM GB
        c.text(PAD_X * k, y * k, FONT_ROW * k, 400, P_WHITE, 1.0, Align::Left, &s.gpu);
        let busy_txt = if !s.gpu_busy.is_nan() {
            format!("{:.0}%", s.gpu_busy)
        } else {
            "--".to_owned()
        };
        c.text(col_mid * k, y * k, FONT_ROW * k, 600, P_ACCENT, 1.0, Align::Right, &busy_txt);
        let vram_txt = if has_vram {
            format!("{:.1} GB", gb(s.vram.used))
        } else {
            "--".to_owned()
        };
        c.text(col_right * k, y * k, FONT_ROW * k, 600, P_ACCENT, 1.0, Align::Right, &vram_txt);
        y += ROW_H;

        // Row 4: SESSION | HH:MM:SS
        draw_kv(&mut c, k, y, "SESSION", P_LABEL, &s.session, P_WHITE);

        cur_y += sys_h + CARD_GAP;
    }

    // ── CARD 02 (or 01 in Medium) // FRAME TELEMETRY ────────────────────────
    let telem_title = if full {
        "02 // FRAME TELEMETRY"
    } else {
        "01 // FRAME TELEMETRY"
    };
    let mut y = draw_card(
        &mut c,
        k,
        0.0,
        cur_y,
        CARD_W,
        telem_h,
        telem_title,
        !full,
    );

    // Left: Boxed FPS badge
    let badge_x = PAD_X;
    let badge_y = y;
    let badge_w = 84.0;
    let badge_h = 35.0;
    c.fill_rounded_rect(
        badge_x * k,
        badge_y * k,
        badge_w * k,
        badge_h * k,
        4.0 * k,
        BADGE_BG,
        0.90,
    );
    c.stroke_rounded_rect(
        badge_x * k,
        badge_y * k,
        badge_w * k,
        badge_h * k,
        4.0 * k,
        (1.1 * k).max(1.0),
        BADGE_BORDER,
        0.85,
    );

    let fps_num = if s.fps > 0.0 {
        format!("{:.0}", s.fps)
    } else {
        "-".to_owned()
    };
    let num_w = c.text(
        (badge_x + 8.0) * k,
        (badge_y + 6.0) * k,
        19.0 * k,
        700,
        P_WHITE,
        1.0,
        Align::Left,
        &fps_num,
    ) / k;
    let tag_x = badge_x + 10.0 + num_w;
    if s.generation.0 > 1 {
        c.text(
            tag_x * k,
            (badge_y + 6.0) * k,
            9.5 * k,
            600,
            P_GREEN,
            1.0,
            Align::Left,
            &format!("[{:.0}]", s.screen_fps),
        );
        c.text(
            tag_x * k,
            (badge_y + 17.5) * k,
            9.5 * k,
            600,
            P_FPS_TAG,
            1.0,
            Align::Left,
            "FPS",
        );
    } else {
        c.text(
            tag_x * k,
            (badge_y + 14.0) * k,
            10.0 * k,
            600,
            P_FPS_TAG,
            1.0,
            Align::Left,
            "FPS",
        );
    }

    // Right: Frame ms readout + live Royal Purple bar graph
    let graph_x = badge_x + badge_w + 8.0;
    let graph_w = CARD_W - PAD_X - graph_x;
    let ms_hdr = if s.frame_ms > 0.0 {
        format!("{:.1} MS", s.frame_ms)
    } else {
        "-- MS".to_owned()
    };
    c.text(
        (CARD_W - PAD_X) * k,
        (badge_y - 1.0) * k,
        9.5 * k,
        600,
        P_WHITE,
        1.0,
        Align::Right,
        &ms_hdr,
    );

    let graph_y = badge_y + 12.0;
    let graph_h = badge_h - 12.0;
    c.fill_rounded_rect(
        graph_x * k,
        graph_y * k,
        graph_w * k,
        graph_h * k,
        2.5 * k,
        GRAPH_BG,
        0.75,
    );

    if !s.bars_ms.is_empty() {
        let mut sorted = s.bars_ms.clone();
        sorted.sort_by(f32::total_cmp);
        let median = sorted[sorted.len() / 2];
        let longest = sorted.last().copied().unwrap_or(0.0);
        let top = longest.max(1000.0 / 30.0);

        let bar_step = 2.1f32;
        let max_bars = ((graph_w - 4.0) / bar_step).floor().max(1.0) as usize;
        let start_idx = s.bars_ms.len().saturating_sub(max_bars);
        let slice = &s.bars_ms[start_idx..];
        let x_offset = graph_x + graph_w - 2.0 - (slice.len() as f32) * bar_step;

        for (i, &ms) in slice.iter().enumerate() {
            let frac = (ms / top).clamp(0.06, 1.0);
            let bh = frac * (graph_h - 2.0);
            let bx = x_offset + (i as f32) * bar_step;
            let by = graph_y + graph_h - 1.0 - bh;
            let color = if median > 0.0 && ms > 2.0 * median {
                P_PINK
            } else if median > 0.0 && ms > 1.5 * median {
                P_AMBER
            } else {
                P_BAR
            };
            c.fill_rect(bx * k, by * k, (1.4 * k).max(1.0), bh * k, color, 0.92);
            if color == P_BAR {
                c.fill_rect(
                    bx * k,
                    by * k,
                    (1.4 * k).max(1.0),
                    (1.2 * k).max(1.0),
                    P_BAR_CAP,
                    0.95,
                );
            }
        }
    }

    y += 43.0;

    // Lows
    draw_low_row(
        &mut c,
        k,
        y,
        larp_core::i18n::text("perf.1pct_low"),
        s.counted.then_some(s.low1_ms),
        P_PINK,
    );
    y += ROW_H;
    draw_low_row(
        &mut c,
        k,
        y,
        larp_core::i18n::text("perf.01pct_low"),
        s.counted.then_some(s.low01_ms),
        P_PINK,
    );
    y += ROW_H;
    draw_low_row(
        &mut c,
        k,
        y,
        larp_core::i18n::text("perf.longest"),
        s.counted.then_some(s.longest_ms),
        P_AMBER,
    );
    y += ROW_H;

    if has_gpu_line {
        let busy = if s.gpu_busy.is_nan() {
            "-".to_owned()
        } else {
            format!("{:.0}%", s.gpu_busy)
        };
        draw_kv(
            &mut c,
            k,
            y,
            "GPU",
            P_LABEL,
            &format!("{busy}   {:.0} MB/frame", s.gpu_copied_mb),
            P_WHITE,
        );
        y += ROW_H;
    }

    draw_kv(
        &mut c,
        k,
        y,
        "RAM",
        P_LABEL,
        &format!("{:.1} GB", gb(s.ram_ws)),
        P_WHITE,
    );
    y += ROW_H;

    if !full {
        draw_kv(
            &mut c,
            k,
            y,
            "Commit",
            P_LABEL,
            &format!("{:.1} GB", gb(s.ram_commit)),
            P_WHITE,
        );
        y += ROW_H;
    }

    if has_vram {
        let vram_col = if s.vram.used > s.vram.budget {
            P_PINK
        } else {
            P_WHITE
        };
        draw_kv(
            &mut c,
            k,
            y,
            "VRAM",
            P_LABEL,
            &format!(
                "{:.1} / {:.1} / {:.1} GB",
                gb(s.vram.used),
                gb(s.vram.target),
                gb(s.vram.budget)
            ),
            vram_col,
        );
    }

    cur_y += telem_h + CARD_GAP;

    // ── CARD 03 (or 02 in Medium) // MEMORY ALLOCATION ──────────────────────
    if mem_h > 0.0 {
        let mem_title = if full {
            "03 // MEMORY ALLOCATION"
        } else {
            "02 // MEMORY ALLOCATION"
        };
        let mut y = draw_card(&mut c, k, 0.0, cur_y, CARD_W, mem_h, mem_title, false);

        if has_vram {
            let bar_x = PAD_X;
            let bar_w = CARD_W - PAD_X * 2.0;
            let bar_h = 9.0;
            c.fill_rounded_rect(
                bar_x * k,
                y * k,
                bar_w * k,
                bar_h * k,
                3.0 * k,
                GRAPH_BG,
                0.90,
            );

            let scale_b = s.vram.bar_scale.max(1) as f64;
            let mut sx = bar_x + 1.0;
            let inner_w = bar_w - 2.0;
            for &(bytes, color) in &s.vram.bar_segments {
                let sw = (bytes as f64 / scale_b) as f32 * inner_w;
                if sw >= 1.2 {
                    let draw_w = (sw - 1.0).max(1.0);
                    c.fill_rect(
                        sx * k,
                        (y + 1.0) * k,
                        draw_w * k,
                        (bar_h - 2.0) * k,
                        color,
                        0.95,
                    );
                    sx += sw;
                }
            }

            // Budget tick mark
            if s.vram.budget > 0 && s.vram.budget < s.vram.bar_scale {
                let bx = bar_x + 1.0 + (s.vram.budget as f64 / scale_b) as f32 * inner_w;
                c.fill_rect(
                    bx * k,
                    (y - 1.0) * k,
                    (1.5 * k).max(1.0),
                    (bar_h + 2.0) * k,
                    P_WHITE,
                    0.90,
                );
            }
            c.stroke_rounded_rect(
                bar_x * k,
                y * k,
                bar_w * k,
                bar_h * k,
                3.0 * k,
                (1.0 * k).max(1.0),
                CARD_DIVIDER,
                0.75,
            );
            y += 16.0;

            for row in &s.vram.rows {
                let name_col = if row.dim_name { P_LABEL } else { row.color };
                draw_kv(&mut c, k, y, &row.name, name_col, &fmt_size(row.bytes), P_WHITE);
                y += ROW_H;
            }

            if has_shared {
                let sh_col = if s.vram.shared_used > s.vram.shared_budget {
                    P_PINK
                } else {
                    P_WHITE
                };
                draw_kv(
                    &mut c,
                    k,
                    y,
                    larp_core::i18n::text("perf.shared"),
                    P_LABEL,
                    &format!("{:.1} / {:.1} GB", gb(s.vram.shared_used), gb(s.vram.shared_budget)),
                    sh_col,
                );
                y += ROW_H;
            }
        }

        if full {
            draw_kv(&mut c, k, y, "host pools", P_LABEL, &fmt_size(s.host_pools), P_WHITE);
        } else {
            draw_kv(
                &mut c,
                k,
                y,
                larp_core::i18n::text("perf.pipelines"),
                P_LABEL,
                &format!("{}", s.pipelines_total),
                P_WHITE,
            );
            y += ROW_H;
            if has_compiling {
                let queued = s.pipelines_waiting.saturating_sub(s.pipelines_making);
                draw_kv(
                    &mut c,
                    k,
                    y,
                    larp_core::i18n::text("perf.compiling"),
                    P_AMBER,
                    &larp_core::i18n::format(
                        "perf.compiling_detail",
                        &[&s.pipelines_making, &queued],
                    ),
                    P_AMBER,
                );
            }
        }

        cur_y += mem_h + CARD_GAP;
    }

    // ── CARD 04 // PIPELINE & UPSCALE (Full only) ───────────────────────────
    if full {
        let mut y = draw_card(
            &mut c,
            k,
            0.0,
            cur_y,
            CARD_W,
            pipe_h,
            "04 // PIPELINE & UPSCALE",
            false,
        );

        match &s.upscaler {
            Some((label, render, output)) => {
                draw_kv(&mut c, k, y, "UPSCALER", P_LABEL, label, P_ACCENT);
                y += ROW_H;
                draw_kv(
                    &mut c,
                    k,
                    y,
                    "RESOLUTION",
                    P_LABEL,
                    &format!("{}x{} -> {}x{}", render[0], render[1], output[0], output[1]),
                    P_WHITE,
                );
                y += ROW_H;
            }
            None => {
                draw_kv(&mut c, k, y, "UPSCALER", P_LABEL, "Native", P_LABEL);
                y += ROW_H;
            }
        }

        if s.generation.0 > 1 {
            draw_kv(
                &mut c,
                k,
                y,
                "FRAME GEN",
                P_LABEL,
                &format!("{}X {}", s.generation.0, s.fg_name.to_ascii_uppercase()),
                P_GREEN,
            );
        } else {
            draw_kv(&mut c, k, y, "FRAME GEN", P_LABEL, "OFF", P_PINK);
        }
        y += ROW_H;

        draw_kv(&mut c, k, y, "PROFILE", P_LABEL, &s.profile, P_WHITE);
        y += ROW_H;

        draw_kv(
            &mut c,
            k,
            y,
            larp_core::i18n::text("perf.pipelines"),
            P_LABEL,
            &format!("{}", s.pipelines_total),
            P_WHITE,
        );
        y += ROW_H;

        if has_compiling {
            let queued = s.pipelines_waiting.saturating_sub(s.pipelines_making);
            draw_kv(
                &mut c,
                k,
                y,
                larp_core::i18n::text("perf.compiling"),
                P_AMBER,
                &larp_core::i18n::format(
                    "perf.compiling_detail",
                    &[&s.pipelines_making, &queued],
                ),
                P_AMBER,
            );
        }
    }

    c
}
