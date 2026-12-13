//! DARP and PLAY as Darp's own hand-drawn block letters, in the style of the
//! billboard in the background picture: heavy white letters, a rounded
//! single-storey "a", a thick dark outline and a hard drop shadow.
//!
//! The letters are SVG path data (cap height 100 units, `M H V L Q Z` only).
//! This module parses them and fits a word into a rectangle; it is pure (no
//! Direct2D types). `d2d` builds the path geometry and draws it: the shadow
//! (fill and outline, moved by [`SHADOW`]), then the outline, then the fill.

use super::RectF;

/// Cap height of the letters, in glyph units.
pub const CAP: f32 = 100.0;
/// Space between two letters of a word, in glyph units.
pub const GAP: f32 = 7.0;
/// The outline's stroke width (drawn under the fill, so half of it shows).
pub const OUTLINE_WIDTH: f32 = 2.0 * 9.0;
/// How far the hard shadow is moved, right and down, in glyph units.
pub const SHADOW: (f32, f32) = (5.0, 6.0);
/// Outline and shadow colour, `0xRRGGBB`.
pub const INK: u32 = 0x12_06_24;

/// Each letter: the character, its advance (width) and its outline. Inner
/// figures are the counters (filled with the alternate rule).
const GLYPHS: [(char, f32, &str); 6] = [
    (
        'D',
        88.0,
        "M0,0 H56 Q88,0 88,32 V68 Q88,100 56,100 H0 Z M30,24 H52 Q58,24 58,30 V70 Q58,76 52,76 H30 Z",
    ),
    (
        'a',
        86.0,
        "M9,0 H72 Q86,0 86,14 V100 H15 Q0,100 0,85 V55 Q0,40 15,40 H57 V25 H9 Z M28,61 H57 V79 H28 Z",
    ),
    (
        'R',
        90.0,
        "M0,0 H57 Q87,0 87,29 V36 Q87,52 74,58 L90,100 H59 L48,65 H30 V100 H0 Z M30,22 H51 Q58,22 58,29 V37 Q58,44 51,44 H30 Z",
    ),
    (
        'P',
        87.0,
        "M0,0 H56 Q87,0 87,31 V39 Q87,69 56,69 H30 V100 H0 Z M30,22 H51 Q58,22 58,29 V40 Q58,47 51,47 H30 Z",
    ),
    ('L', 78.0, "M0,0 H30 V74 H78 V100 H0 Z"),
    ('Y', 88.0, "M0,0 H31 L44,32 L57,0 H88 L59,57 V100 H29 V57 Z"),
];

/// One piece of a figure's outline, ending at its last point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    Line {
        x: f32,
        y: f32,
    },
    /// A quadratic Bézier through control point `(cx, cy)`.
    Quad {
        cx: f32,
        cy: f32,
        x: f32,
        y: f32,
    },
}

impl Segment {
    fn end(self) -> (f32, f32) {
        match self {
            Segment::Line { x, y } | Segment::Quad { x, y, .. } => (x, y),
        }
    }

    fn moved(self, dx: f32) -> Self {
        match self {
            Segment::Line { x, y } => Segment::Line { x: x + dx, y },
            Segment::Quad { cx, cy, x, y } => Segment::Quad {
                cx: cx + dx,
                cy,
                x: x + dx,
                y,
            },
        }
    }
}

/// A closed or open outline: a start point and the segments from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub start: (f32, f32),
    pub segments: Vec<Segment>,
    pub closed: bool,
}

#[cfg(test)]
impl Figure {
    /// The start point and every segment's end point, in order.
    pub fn points(&self) -> Vec<(f32, f32)> {
        std::iter::once(self.start)
            .chain(self.segments.iter().map(|s| s.end()))
            .collect()
    }
}

/// The figures of SVG path data with absolute `M`, `H`, `V`, `L`, `Q` and
/// `Z` commands. Anything else (relative or curve commands other than `Q`,
/// a drawing command before the first `M`, a missing number) is an error.
pub fn parse(d: &str) -> Result<Vec<Figure>, String> {
    let tokens = tokens(d)?;
    let mut figures: Vec<Figure> = Vec::new();
    let mut at = (0.0, 0.0);
    let mut i = 0;
    let mut command = None;
    while i < tokens.len() {
        // A number where a command is due repeats the last one (SVG), a
        // move then being a line.
        let cmd = match tokens[i] {
            Token::Command(c) => {
                i += 1;
                c
            }
            Token::Number(_) => match command {
                Some('M') => 'L',
                Some(c) if c != 'Z' => c,
                _ => return Err(format!("a number with no command at token {i}")),
            },
        };
        command = Some(cmd);
        let arity = match cmd {
            'M' | 'L' => 2,
            'H' | 'V' => 1,
            'Q' => 4,
            'Z' => 0,
            other => return Err(format!("command {other:?} is not used by the letters")),
        };
        let mut n = [0.0f32; 4];
        for slot in n.iter_mut().take(arity) {
            match tokens.get(i) {
                Some(Token::Number(v)) => *slot = *v,
                _ => return Err(format!("{cmd} needs {arity} numbers")),
            }
            i += 1;
        }
        if cmd == 'M' {
            at = (n[0], n[1]);
            figures.push(Figure {
                start: at,
                segments: Vec::new(),
                closed: false,
            });
            continue;
        }
        let Some(figure) = figures.last_mut().filter(|f| !f.closed) else {
            return Err(format!("{cmd} before an M"));
        };
        let segment = match cmd {
            'L' => Segment::Line { x: n[0], y: n[1] },
            'H' => Segment::Line { x: n[0], y: at.1 },
            'V' => Segment::Line { x: at.0, y: n[0] },
            'Q' => Segment::Quad {
                cx: n[0],
                cy: n[1],
                x: n[2],
                y: n[3],
            },
            _ => {
                figure.closed = true;
                at = figure.start;
                continue;
            }
        };
        at = segment.end();
        figure.segments.push(segment);
    }
    Ok(figures)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Command(char),
    Number(f32),
}

/// Path data split into commands and numbers (separated by spaces or
/// commas, or by the next command letter).
fn tokens(d: &str) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    let mut chars = d.char_indices().peekable();
    while let Some(&(start, c)) = chars.peek() {
        if c.is_whitespace() || c == ',' {
            chars.next();
        } else if c.is_ascii_alphabetic() {
            out.push(Token::Command(c));
            chars.next();
        } else if c.is_ascii_digit() || matches!(c, '-' | '+' | '.') {
            let mut end = start + c.len_utf8();
            chars.next();
            while let Some(&(i, c)) = chars.peek() {
                if c.is_ascii_digit() || c == '.' {
                    end = i + c.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            let text = &d[start..end];
            let value = text
                .parse::<f32>()
                .map_err(|_| format!("{text:?} is not a number"))?;
            out.push(Token::Number(value));
        } else {
            return Err(format!("unexpected {c:?} at byte {start}"));
        }
    }
    Ok(out)
}

/// A word set in the letters: its figures, placed one after another with
/// [`GAP`] between letters, and its width in glyph units.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub figures: Vec<Figure>,
    pub width: f32,
}

/// `text` in the letters; `A` is drawn as the rounded "a". `None` when a
/// letter is not drawn (only D, A, R, P, L and Y are).
pub fn word(text: &str) -> Option<Word> {
    let mut figures = Vec::new();
    let mut x = 0.0;
    for (i, ch) in text.chars().enumerate() {
        let ch = if ch == 'A' { 'a' } else { ch };
        let &(_, advance, d) = GLYPHS.iter().find(|g| g.0 == ch)?;
        if i > 0 {
            x += GAP;
        }
        // The table is fixed and tested, so it always parses.
        let letter = parse(d).ok()?;
        figures.extend(letter.into_iter().map(|f| Figure {
            start: (f.start.0 + x, f.start.1),
            segments: f.segments.into_iter().map(|s| s.moved(x)).collect(),
            closed: f.closed,
        }));
        x += advance;
    }
    Some(Word { figures, width: x })
}

/// Where a word is drawn: `scale` device pixels per glyph unit, and the
/// device-pixel position of the glyphs' origin (top left of the first
/// letter's cap box).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub scale: f32,
    pub x: f32,
    pub y: f32,
}

/// The extent of a word `width` units wide with its outline and shadow, as
/// (left, top, right, bottom) in glyph units.
pub fn extent(width: f32) -> (f32, f32, f32, f32) {
    let half = OUTLINE_WIDTH / 2.0;
    (-half, -half, width + half + SHADOW.0, CAP + half + SHADOW.1)
}

/// The largest size at which a word `width` units wide, with its outline
/// and shadow, fits in `rect` (aspect kept): centred vertically, and
/// horizontally centred when `centre`, else at the left edge.
pub fn fit(width: f32, rect: RectF, centre: bool) -> Fit {
    let (l, t, r, b) = extent(width);
    let scale = (rect.w / (r - l)).min(rect.h / (b - t)).max(0.0);
    let (w, h) = ((r - l) * scale, (b - t) * scale);
    let left = if centre {
        rect.x + (rect.w - w) / 2.0
    } else {
        rect.x
    };
    let top = rect.y + (rect.h - h) / 2.0;
    Fit {
        scale,
        x: left - l * scale,
        y: top - t * scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyph(ch: char) -> (f32, &'static str) {
        let (_, advance, d) = GLYPHS
            .iter()
            .find(|g| g.0 == ch)
            .unwrap_or_else(|| panic!("no {ch}"));
        (*advance, d)
    }

    /// Points per figure (start plus segment ends), counted by hand from
    /// the path data.
    #[test]
    fn each_letter_parses_into_closed_figures_with_the_drawn_points() {
        let expected: [(char, &[usize]); 6] = [
            ('D', &[6, 6]),
            ('a', &[11, 4]),
            ('R', &[11, 6]),
            ('P', &[8, 6]),
            ('L', &[6]),
            ('Y', &[9]),
        ];
        for (ch, counts) in expected {
            let (advance, d) = glyph(ch);
            let figures = parse(d).unwrap_or_else(|e| panic!("{ch}: {e}"));
            let got: Vec<usize> = figures.iter().map(|f| f.points().len()).collect();
            assert_eq!(got, counts, "{ch}");
            assert!(figures.iter().all(|f| f.closed), "{ch} has an open figure");
            // Every point is inside the letter's box, and the box is as
            // wide as the advance says.
            let points: Vec<(f32, f32)> = figures.iter().flat_map(Figure::points).collect();
            assert!(
                points
                    .iter()
                    .all(|&(x, y)| (0.0..=advance).contains(&x) && (0.0..=CAP).contains(&y)),
                "{ch}: {points:?}"
            );
            let right = points.iter().map(|p| p.0).fold(0.0, f32::max);
            assert_eq!(right, advance, "{ch}");
        }
    }

    #[test]
    fn parser_reads_each_command() {
        let figures = parse("M1,2 H5 V7 L-1.5,3.25 Q4,4 6 , 8 Z M0 0 L1,1").unwrap();
        assert_eq!(figures.len(), 2);
        assert_eq!(figures[0].start, (1.0, 2.0));
        assert_eq!(
            figures[0].segments,
            [
                Segment::Line { x: 5.0, y: 2.0 },
                Segment::Line { x: 5.0, y: 7.0 },
                Segment::Line { x: -1.5, y: 3.25 },
                Segment::Quad {
                    cx: 4.0,
                    cy: 4.0,
                    x: 6.0,
                    y: 8.0
                },
            ]
        );
        assert!(figures[0].closed);
        assert_eq!(figures[1].points(), [(0.0, 0.0), (1.0, 1.0)]);
        assert!(!figures[1].closed, "no Z: left open");
    }

    #[test]
    fn parser_refuses_what_the_letters_do_not_use() {
        for bad in [
            "M0,0 C1,1 2,2 3,3 Z",
            "m0,0 h5 z",
            "H5 Z",
            "M0,0 L5 Z",
            "M0,0 Hx Z",
            "M0,0 Q1,1 Z",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} parsed");
        }
        assert_eq!(parse(""), Ok(Vec::new()));
    }

    #[test]
    fn word_width_is_the_advances_plus_the_gaps() {
        let darp = word("DARP").expect("DARP");
        assert_eq!(darp.width, 88.0 + 86.0 + 90.0 + 87.0 + 3.0 * GAP);
        assert_eq!(darp.width, 372.0);
        let play = word("PLAY").expect("PLAY");
        assert_eq!(play.width, 87.0 + 78.0 + 86.0 + 88.0 + 3.0 * GAP);
        assert_eq!(play.figures.len(), 2 + 1 + 2 + 1);
        // The second letter starts one advance and a gap to the right: the
        // L of PLAY at 87 + 7.
        assert_eq!(play.figures[2].start, (94.0, 0.0));
        assert_eq!(word("DaRP"), Some(darp));
        assert_eq!(word("DARPX"), None);
        assert_eq!(word("").map(|w| w.width), Some(0.0));
    }

    #[test]
    fn fit_keeps_the_aspect_and_stays_inside_the_rect() {
        for (rect, centre) in [
            (RectF::new(23.0, 40.0, 190.0, 40.0), false),
            (RectF::new(10.0, 10.0, 90.0, 60.0), false),
            (RectF::new(300.0, 200.0, 320.0, 31.0), true),
            (RectF::new(0.0, 0.0, 80.0, 31.0), true),
        ] {
            let width = 372.0;
            let f = fit(width, rect, centre);
            let (l, t, r, b) = extent(width);
            assert!(f.scale > 0.0);
            let (x0, y0) = (f.x + l * f.scale, f.y + t * f.scale);
            let (x1, y1) = (f.x + r * f.scale, f.y + b * f.scale);
            let e = 0.01;
            assert!(
                x0 >= rect.x - e
                    && y0 >= rect.y - e
                    && x1 <= rect.right() + e
                    && y1 <= rect.bottom() + e,
                "{rect:?}: ({x0},{y0})-({x1},{y1})"
            );
            // As large as fits: it touches both sides or both the top and
            // the bottom.
            let full_w = (x1 - x0 - rect.w).abs() < 0.01;
            let full_h = (y1 - y0 - rect.h).abs() < 0.01;
            assert!(full_w || full_h, "{rect:?}");
            // Centred vertically; horizontally centred or at the left.
            assert!(((y0 - rect.y) - (rect.bottom() - y1)).abs() < 0.01);
            if centre {
                assert!(((x0 - rect.x) - (rect.right() - x1)).abs() < 0.01);
            } else {
                assert!((x0 - rect.x).abs() < 0.01);
            }
        }
        assert_eq!(
            extent(372.0),
            (-9.0, -9.0, 372.0 + 9.0 + 5.0, 100.0 + 9.0 + 6.0)
        );
    }
}
