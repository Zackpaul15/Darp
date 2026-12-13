//! Direct2D: the window's render target, the DARP and PLAY letters as path
//! geometry, and the drawing calls widgets use. The faces and text layouts
//! are [`super::text`]'s; what lies under the widgets is
//! [`super::backdrop`]'s.
//!
//! The render target works at 96 DPI, so one Direct2D unit is one device pixel
//! and the widgets' pixel rectangles are drawn as they are; sizes come scaled
//! from `pages::unit`. Glows and soft shadows need Direct2D effects, which
//! need `ID2D1DeviceContext` (Windows 8 and later); without it they are left
//! out and the rest draws the same.
//!
//! What stays the same from one paint to the next is drawn once into a
//! backdrop bitmap per window size and layout: the picture (or the fallback
//! gradient), its tint, the left column, and the soft shadows and glows.
//! Solid brushes are kept per render target, text formats per face, size and
//! alignment.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_COMPOSITE_MODE_SOURCE_OVER,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_FILL_MODE_ALTERNATE, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1Shadow, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LINE_JOIN_ROUND, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_PROPERTY_TYPE_FLOAT, D2D1_PROPERTY_TYPE_VECTOR4,
    D2D1_QUADRATIC_BEZIER_SEGMENT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION,
    D2D1_SHADOW_PROP_COLOR, D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Brush, ID2D1DeviceContext, ID2D1Factory,
    ID2D1HwndRenderTarget, ID2D1PathGeometry, ID2D1RenderTarget, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Interface, Result};

use super::backdrop::{BackdropKey, backdrop, draw_backdrop, picture_bitmap};
use super::picture::{self, Image};
use super::text::{Style, Text};
use super::theme::{self as t, Rgba};
use super::{Model, RectF, logo, pages, widgets};

/// `N` floats as `T`, a value type of the `windows` crate made only of
/// `f32`s (`windows_numerics::Vector2`, `Matrix3x2`).
///
/// Those types live in a crate this launcher does not depend on directly, so
/// they are never named here: `T` is inferred where the value is passed. The
/// size check makes a `T` of any other size a build error.
///
/// # Safety
///
/// `T` must be a `repr(C)` struct of exactly `N` `f32` fields, in the order
/// of `v`.
unsafe fn floats<T: Copy, const N: usize>(v: [f32; N]) -> T {
    const { assert!(size_of::<T>() == size_of::<[f32; N]>()) };
    // SAFETY: the caller promises `T` is `N` `f32`s (`repr(C)`), and the size
    // is checked above; `transmute_copy` reads it unaligned.
    unsafe { std::mem::transmute_copy(&v) }
}

/// A Direct2D point (`D2D_POINT_2F`: `windows_numerics::Vector2`).
///
/// # Safety
///
/// `T` must be the point type, `{ X: f32, Y: f32 }` (see [`floats`]).
unsafe fn pt<T: Copy>(x: f32, y: f32) -> T {
    // SAFETY: the caller's promise, passed on.
    unsafe { floats([x, y]) }
}

/// A Direct2D transform (`D2D_MATRIX_3X2_F`: `windows_numerics::Matrix3x2`)
/// that scales by `scale` and then moves by `(dx, dy)`.
///
/// # Safety
///
/// `T` must be the matrix type, `{ M11, M12, M21, M22, M31, M32: f32 }` (see
/// [`floats`]).
unsafe fn scale_then_move<T: Copy>(scale: f32, dx: f32, dy: f32) -> T {
    // SAFETY: the caller's promise, passed on.
    unsafe { floats([scale, 0.0, 0.0, scale, dx, dy]) }
}

pub(super) fn color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

pub(super) fn d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

/// A word in the drawn letters ([`logo`]), as Direct2D geometry in glyph
/// units.
struct Logo {
    text: &'static str,
    geometry: ID2D1PathGeometry,
    /// Width in glyph units.
    width: f32,
}

/// DARP and PLAY as geometry, and the round-joined stroke of their outline.
/// Device-independent: made once with the factory.
pub struct Logos {
    words: Vec<Logo>,
    round: ID2D1StrokeStyle,
}

impl Logos {
    fn new(factory: &ID2D1Factory) -> Result<Self> {
        let words = ["DARP", "PLAY"]
            .into_iter()
            .map(|text| {
                let word = logo::word(text).ok_or_else(windows::core::Error::empty)?;
                Ok(Logo {
                    text,
                    geometry: geometry(factory, &word)?,
                    width: word.width,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let props = D2D1_STROKE_STYLE_PROPERTIES {
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            ..Default::default()
        };
        let round = unsafe { factory.CreateStrokeStyle(&props, None)? };
        Ok(Self { words, round })
    }
}

/// `word`'s figures as one path geometry, filled with the alternate rule so
/// the inner figures are the letters' counters.
fn geometry(factory: &ID2D1Factory, word: &logo::Word) -> Result<ID2D1PathGeometry> {
    unsafe {
        let geometry = factory.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        sink.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
        for figure in &word.figures {
            sink.BeginFigure(pt(figure.start.0, figure.start.1), D2D1_FIGURE_BEGIN_FILLED);
            for segment in &figure.segments {
                match *segment {
                    logo::Segment::Line { x, y } => sink.AddLine(pt(x, y)),
                    logo::Segment::Quad { cx, cy, x, y } => {
                        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                            point1: pt(cx, cy),
                            point2: pt(x, y),
                        });
                    }
                }
            }
            sink.EndFigure(if figure.closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
        }
        sink.Close()?;
        Ok(geometry)
    }
}

/// Solid brushes of one render target, by colour (its bits).
pub(super) type Brushes = RefCell<HashMap<[u32; 4], ID2D1Brush>>;

/// Draws on a render target: the window's, or an off-screen one.
pub struct Painter<'a> {
    pub(super) rt: &'a ID2D1RenderTarget,
    /// The same target as a device context, for effects; `None` without one.
    pub(super) dc: Option<&'a ID2D1DeviceContext>,
    pub text: &'a Text,
    /// `rt`'s solid brushes.
    pub(super) brushes: &'a Brushes,
    /// `None` when the letters could not be made: DARP and PLAY are then set
    /// in the display face.
    pub(super) logos: Option<&'a Logos>,
    /// Device pixels per reference unit (`pages::unit`).
    pub u: f32,
    /// One device pixel, for hairlines.
    pub px: f32,
}

impl Painter<'_> {
    /// A solid brush of colour `c`, made once per target.
    fn brush(&self, c: Rgba) -> Option<ID2D1Brush> {
        let key = [c.r, c.g, c.b, c.a].map(f32::to_bits);
        if let Some(brush) = self.brushes.borrow().get(&key) {
            return Some(brush.clone());
        }
        let brush: ID2D1Brush = unsafe { self.rt.CreateSolidColorBrush(&color(c), None) }
            .ok()?
            .into();
        self.brushes.borrow_mut().insert(key, brush.clone());
        Some(brush)
    }

    pub fn fill_rect(&self, r: RectF, c: Rgba) {
        if let Some(b) = self.brush(c) {
            unsafe { self.rt.FillRectangle(&d2d_rect(r), &b) };
        }
    }

    fn rounded(r: RectF, radius: f32) -> D2D1_ROUNDED_RECT {
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        D2D1_ROUNDED_RECT {
            rect: d2d_rect(r),
            radiusX: radius,
            radiusY: radius,
        }
    }

    pub fn fill_round(&self, r: RectF, radius: f32, c: Rgba) {
        if let Some(b) = self.brush(c) {
            unsafe { self.rt.FillRoundedRectangle(&Self::rounded(r, radius), &b) };
        }
    }

    /// A border of `width` drawn inside `r`.
    pub fn stroke_round(&self, r: RectF, radius: f32, c: Rgba, width: f32) {
        if let Some(b) = self.brush(c) {
            let inner = r.inset(width / 2.0);
            unsafe {
                self.rt.DrawRoundedRectangle(
                    &Self::rounded(inner, radius - width / 2.0),
                    &b,
                    width,
                    None,
                )
            };
        }
    }

    /// `r` filled with a CSS-style 135° gradient from `from` (top left) to `to`.
    pub fn gradient_round(&self, r: RectF, radius: f32, from: Rgba, to: Rgba) {
        let half = (r.w + r.h) * std::f32::consts::FRAC_1_SQRT_2 / 2.0;
        let d = half * std::f32::consts::FRAC_1_SQRT_2;
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        self.gradient(
            &[(0.0, from), (1.0, to)],
            (cx - d, cy - d),
            (cx + d, cy + d),
            |rt, brush| unsafe { rt.FillRoundedRectangle(&Self::rounded(r, radius), brush) },
        );
    }

    /// `r` filled with a gradient running left to right through `stops`
    /// (position 0..=1, colour), as CSS `linear-gradient(90deg, …)`.
    pub fn gradient_across(&self, r: RectF, stops: &[(f32, Rgba)]) {
        let mid = r.y + r.h / 2.0;
        self.gradient(stops, (r.x, mid), (r.right(), mid), |rt, brush| unsafe {
            rt.FillRectangle(&d2d_rect(r), brush)
        });
    }

    /// A linear gradient brush through `stops` from `start` to `end`,
    /// handed to `fill` (interpolated in sRGB, like CSS).
    fn gradient(
        &self,
        stops: &[(f32, Rgba)],
        start: (f32, f32),
        end: (f32, f32),
        fill: impl FnOnce(&ID2D1RenderTarget, &ID2D1Brush),
    ) {
        let stops: Vec<D2D1_GRADIENT_STOP> = stops
            .iter()
            .map(|&(position, c)| D2D1_GRADIENT_STOP {
                position,
                color: color(c),
            })
            .collect();
        unsafe {
            let Ok(collection) = self.rt.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) else {
                return;
            };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: pt(start.0, start.1),
                endPoint: pt(end.0, end.1),
            };
            if let Ok(brush) = self.rt.CreateLinearGradientBrush(&props, None, &collection) {
                fill(self.rt, &brush.into());
            }
        }
    }

    pub fn line(&self, from: (f32, f32), to: (f32, f32), c: Rgba, width: f32) {
        if let Some(b) = self.brush(c) {
            unsafe {
                self.rt
                    .DrawLine(pt(from.0, from.1), pt(to.0, to.1), &b, width, None)
            };
        }
    }

    pub fn circle(&self, centre: (f32, f32), radius: f32, c: Rgba, width: f32) {
        if let Some(b) = self.brush(c) {
            unsafe {
                let ellipse = D2D1_ELLIPSE {
                    point: pt(centre.0, centre.1),
                    radiusX: radius,
                    radiusY: radius,
                };
                self.rt.DrawEllipse(&ellipse, &b, width, None)
            };
        }
    }

    /// A polygon through `points`: filled when `fill`, else stroked at
    /// `width` (closed when `closed`).
    pub fn path(&self, points: &[(f32, f32)], c: Rgba, fill: bool, closed: bool, width: f32) {
        let (Some(first), Some(b)) = (points.first(), self.brush(c)) else {
            return;
        };
        unsafe {
            let Ok(factory) = self.rt.GetFactory() else {
                return;
            };
            let Ok(geometry) = factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geometry.Open() else {
                return;
            };
            let begin = if fill {
                D2D1_FIGURE_BEGIN_FILLED
            } else {
                D2D1_FIGURE_BEGIN_HOLLOW
            };
            sink.BeginFigure(pt(first.0, first.1), begin);
            for p in &points[1..] {
                sink.AddLine(pt(p.0, p.1));
            }
            sink.EndFigure(if closed || fill {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            if sink.Close().is_err() {
                return;
            }
            if fill {
                self.rt.FillGeometry(&geometry, &b, None);
            } else {
                self.rt.DrawGeometry(&geometry, &b, width, None);
            }
        }
    }

    /// `s` on one line in `r`, set in `style`, in colour `c` (see `Text::layout`).
    pub fn text(&self, s: &str, r: RectF, style: Style, c: Rgba) {
        let (Ok(layout), Some(b)) = (self.text.layout(s, style, r.w, r.h), self.brush(c)) else {
            return;
        };
        unsafe {
            self.rt
                .DrawTextLayout(pt(r.x, r.y), &layout, &b, D2D1_DRAW_TEXT_OPTIONS_NONE)
        };
    }

    /// As [`Painter::text`], over a copy of it in `shadow` one pixel lower:
    /// readable over the bright parts of the picture.
    pub fn text_shadowed(&self, s: &str, r: RectF, style: Style, c: Rgba, shadow: Rgba) {
        self.text(
            s,
            RectF {
                y: r.y + self.px,
                ..r
            },
            style,
            shadow,
        );
        self.text(s, r, style, c);
    }

    /// `s` wrapped onto as many lines as it needs from the top of `r` (see
    /// `Text::paragraph`); returns the height it takes. Lines past `r` are
    /// drawn too: clip first to cut them.
    pub fn paragraph(&self, s: &str, r: RectF, style: Style, c: Rgba) -> f32 {
        let (Ok(layout), Some(b)) = (self.text.paragraph(s, style, r.w, r.h), self.brush(c)) else {
            return 0.0;
        };
        unsafe {
            self.rt
                .DrawTextLayout(pt(r.x, r.y), &layout, &b, D2D1_DRAW_TEXT_OPTIONS_NONE)
        };
        Text::height(&layout)
    }

    pub fn measure(&self, s: &str, style: Style) -> f32 {
        self.text.measure(s, style)
    }

    /// The drawn word `text` (DARP or PLAY, [`logo`]) as large as fits in
    /// `r`, centred vertically, and horizontally when `centre`, else at the
    /// left: a hard shadow, the dark outline, then the letters in `fill`.
    /// Returns false when the letters are not available (nothing drawn).
    pub fn logo(&self, text: &str, r: RectF, centre: bool, fill: Rgba) -> bool {
        let Some(logos) = self.logos else {
            return false;
        };
        let Some(word) = logos.words.iter().find(|w| w.text == text) else {
            return false;
        };
        let (Some(ink), Some(face)) = (self.brush(t::rgb(logo::INK)), self.brush(fill)) else {
            return false;
        };
        let f = logo::fit(word.width, r, centre);
        let g = &word.geometry;
        let width = logo::OUTLINE_WIDTH;
        let (sx, sy) = logo::SHADOW;
        unsafe {
            // The transform scales the stroke too: the widths stay in glyph
            // units.
            self.rt.SetTransform(&scale_then_move(
                f.scale,
                f.x + sx * f.scale,
                f.y + sy * f.scale,
            ));
            self.rt.FillGeometry(g, &ink, None);
            self.rt.DrawGeometry(g, &ink, width, &logos.round);
            self.rt.SetTransform(&scale_then_move(f.scale, f.x, f.y));
            self.rt.DrawGeometry(g, &ink, width, &logos.round);
            self.rt.FillGeometry(g, &face, None);
            self.rt.SetTransform(&scale_then_move(1.0, 0.0, 0.0));
        }
        true
    }

    pub fn clip(&self, r: RectF) {
        unsafe {
            self.rt
                .PushAxisAlignedClip(&d2d_rect(r), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE)
        };
    }

    pub fn unclip(&self) {
        unsafe { self.rt.PopAxisAlignedClip() };
    }

    /// `bitmap` drawn into `dest`, smoothly scaled (high-quality cubic with
    /// a device context, else linear).
    pub(super) fn bitmap(&self, bitmap: &ID2D1Bitmap, dest: RectF) {
        unsafe {
            match self.dc {
                Some(dc) => dc.DrawBitmap(
                    bitmap,
                    Some(&d2d_rect(dest)),
                    1.0,
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    None,
                    None,
                ),
                None => self.rt.DrawBitmap(
                    bitmap,
                    Some(&d2d_rect(dest)),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                ),
            }
        }
    }

    /// A soft glow or shadow of what `shape` draws: `shape` is drawn into an
    /// off-screen bitmap the size of the target, and each pass is a Direct2D
    /// shadow effect of it (blur `sigma` pixels, `colour`), moved down `drop`.
    /// Only the passes are drawn here, not the shape itself.
    ///
    /// Drawn into the backdrop, so it runs when the size or layout changes,
    /// not on every paint.
    pub fn glow(&self, passes: &[(f32, Rgba)], drop: f32, shape: impl Fn(&Painter)) {
        let Some(dc) = self.dc else {
            return;
        };
        unsafe {
            let Ok(layer) = self.rt.CreateCompatibleRenderTarget(
                None,
                None,
                None,
                D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
            ) else {
                return;
            };
            layer.BeginDraw();
            layer.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            layer.Clear(Some(&color(t::rgba(0, 0.0))));
            let brushes = Brushes::default();
            shape(&Painter {
                rt: &layer,
                dc: None,
                text: self.text,
                brushes: &brushes,
                logos: self.logos,
                u: self.u,
                px: self.px,
            });
            if layer.EndDraw(None, None).is_err() {
                return;
            }
            let Ok(bitmap) = layer.GetBitmap() else {
                return;
            };
            for &(sigma, colour) in passes {
                let Ok(effect) = dc.CreateEffect(&CLSID_D2D1Shadow) else {
                    continue;
                };
                effect.SetInput(0, &bitmap, true);
                let rgba = [colour.r, colour.g, colour.b, colour.a];
                let rgba: Vec<u8> = rgba.iter().flat_map(|v| v.to_ne_bytes()).collect();
                let set = effect
                    .SetValue(
                        D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
                        D2D1_PROPERTY_TYPE_FLOAT,
                        &sigma.max(0.0).to_ne_bytes(),
                    )
                    .and_then(|()| {
                        effect.SetValue(
                            D2D1_SHADOW_PROP_COLOR.0 as u32,
                            D2D1_PROPERTY_TYPE_VECTOR4,
                            &rgba,
                        )
                    });
                let (Ok(()), Ok(image)) = (set, effect.GetOutput()) else {
                    continue;
                };
                let offset = pt(0.0, drop);
                dc.DrawImage(
                    &image,
                    Some(&raw const offset),
                    None,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    D2D1_COMPOSITE_MODE_SOURCE_OVER,
                );
            }
        }
    }
}

/// What the caller does after [`Renderer::paint`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Painted {
    Done,
    /// No render target could be made: nothing was drawn, so the caller
    /// paints the window some other way (it has no background brush).
    NotDrawn,
    /// The device was lost and the target dropped: paint again.
    Again,
}

/// The window's render target and what is made for it.
struct Target {
    rt: ID2D1HwndRenderTarget,
    dc: Option<ID2D1DeviceContext>,
    brushes: Brushes,
    /// The picture as a bitmap of this target: `None` until first needed,
    /// `Some(None)` when it could not be made (the fallback is drawn).
    picture: Option<Option<ID2D1Bitmap>>,
    /// Everything under the widgets, drawn once for its key.
    backdrop: Option<(BackdropKey, ID2D1Bitmap)>,
}

/// Draws the launcher window.
pub struct Renderer {
    factory: ID2D1Factory,
    text: Text,
    logos: Option<Logos>,
    /// The decoded background picture; `None` when it did not decode.
    picture: Option<Image>,
    target: Option<Target>,
}

impl Renderer {
    /// `picture` is the background picture's file (`picture::JPEG`); when it
    /// does not decode, the purple gradient of `background` is drawn instead.
    pub fn new(picture: &[u8]) -> Result<Self> {
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        Ok(Self {
            logos: Logos::new(&factory).ok(),
            factory,
            text: Text::new()?,
            picture: picture::decode(picture).ok(),
            target: None,
        })
    }

    /// Draws `picture` from the next paint on, with the same cover fit and
    /// tint; `None`: the purple gradient, as when the picture did not
    /// decode (R40: the owner's picture, or the built-in one again).
    pub fn set_picture(&mut self, picture: Option<Image>) {
        self.picture = picture;
        if let Some(target) = self.target.as_mut() {
            target.picture = None;
            target.backdrop = None;
        }
    }

    /// The window's client area changed size.
    pub fn resize(&mut self, width: u32, height: u32) {
        if let Some(target) = &self.target {
            let size = D2D_SIZE_U { width, height };
            if unsafe { target.rt.Resize(&size) }.is_err() {
                self.target = None;
            }
        }
    }

    /// No picture: the purple gradient of `background` under the widgets
    /// (the All graphics settings window, as the design reference draws it).
    pub fn plain() -> Result<Self> {
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        Ok(Self {
            logos: None,
            factory,
            text: Text::new()?,
            picture: None,
            target: None,
        })
    }

    /// Paints `model`'s page into `hwnd` as for `dpi`.
    pub fn paint(&mut self, hwnd: HWND, model: &Model, dpi: f32) -> Painted {
        self.paint_widgets(hwnd, |client| {
            (
                pages::unit(client, dpi),
                pages::layout_page(model.page, client, dpi, model),
            )
        })
    }

    /// Paints into `hwnd` the widgets `layout` gives for its client area,
    /// with the unit it gives (device pixels per reference unit).
    pub fn paint_widgets(
        &mut self,
        hwnd: HWND,
        layout: impl FnOnce(RectF) -> (f32, Vec<widgets::Widget>),
    ) -> Painted {
        let mut rc = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut rc) }.is_err() {
            return Painted::Done;
        }
        let (w, h) = (
            (rc.right - rc.left).max(0) as u32,
            (rc.bottom - rc.top).max(0) as u32,
        );
        if w == 0 || h == 0 {
            return Painted::Done;
        }
        if self.target.is_none() {
            match self.create_target(hwnd, w, h) {
                Ok(target) => self.target = Some(target),
                Err(_) => return Painted::NotDrawn,
            }
        }
        let Some(target) = self.target.as_mut() else {
            return Painted::Done;
        };
        if target.picture.is_none() {
            target.picture = Some(
                self.picture
                    .as_ref()
                    .and_then(|image| picture_bitmap(&target.rt, image).ok()),
            );
        }

        let client = RectF::new(0.0, 0.0, w as f32, h as f32);
        let (u, widgets) = layout(client);
        let key = BackdropKey {
            w,
            h,
            u,
            parts: widgets::backdrop_parts(&widgets),
        };
        if target.backdrop.as_ref().is_none_or(|(k, _)| *k != key) {
            target.backdrop = None;
            let image = self.picture.as_ref().map(|i| (i.width, i.height));
            let painter = Painter {
                rt: &target.rt,
                dc: target.dc.as_ref(),
                text: &self.text,
                brushes: &target.brushes,
                logos: self.logos.as_ref(),
                u,
                px: 1.0,
            };
            let picture = target.picture.as_ref().and_then(|p| p.as_ref());
            if let Some(bitmap) = backdrop(&painter, picture.zip(image), &widgets, client) {
                target.backdrop = Some((key, bitmap));
            }
        }

        let rt: &ID2D1RenderTarget = &target.rt;
        let result = unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&color(t::rgb(t::BG_END))));
            let painter = Painter {
                rt,
                dc: target.dc.as_ref(),
                text: &self.text,
                brushes: &target.brushes,
                logos: self.logos.as_ref(),
                u,
                px: 1.0,
            };
            match &target.backdrop {
                Some((_, bitmap)) => rt.DrawBitmap(
                    bitmap,
                    Some(&d2d_rect(client)),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                    None,
                ),
                // No off-screen bitmap: the same drawing, straight on the
                // window, every paint.
                None => {
                    let picture = target.picture.as_ref().and_then(|p| p.as_ref());
                    let image = self.picture.as_ref().map(|i| (i.width, i.height));
                    draw_backdrop(&painter, picture.zip(image), &widgets, client);
                }
            }
            widgets::draw_all(&painter, &widgets);
            rt.EndDraw(None, None)
        };
        match result {
            Err(e) if e.code() == D2DERR_RECREATE_TARGET => {
                self.target = None;
                Painted::Again
            }
            _ => Painted::Done,
        }
    }

    fn create_target(&self, hwnd: HWND, w: u32, h: u32) -> Result<Target> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            // One unit per pixel: the layout is in device pixels.
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: w,
                height: h,
            },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        let rt = unsafe { self.factory.CreateHwndRenderTarget(&props, &hwnd_props)? };
        if let Some(params) = &self.text.params {
            unsafe { rt.SetTextRenderingParams(params) };
        }
        let dc = rt.cast::<ID2D1DeviceContext>().ok();
        Ok(Target {
            rt,
            dc,
            brushes: Brushes::default(),
            picture: None,
            backdrop: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_and_transforms_are_floats() {
        let p: [f32; 2] = unsafe { pt(1.5, -2.0) };
        assert_eq!(p, [1.5, -2.0]);
        let m: [f32; 6] = unsafe { scale_then_move(2.0, 3.0, 4.0) };
        assert_eq!(m, [2.0, 0.0, 0.0, 2.0, 3.0, 4.0]);
    }

    /// The two words become geometry whose bounds are the letters' box.
    #[test]
    fn logos_become_geometry_of_the_word_size() {
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }.unwrap();
        let logos = Logos::new(&factory).expect("letters");
        for (text, width) in [("DARP", 372.0), ("PLAY", 360.0)] {
            let word = logos.words.iter().find(|w| w.text == text).unwrap();
            assert_eq!(word.width, width);
            let bounds = unsafe { word.geometry.GetBounds(None) }.unwrap();
            assert_eq!(
                (bounds.left, bounds.top, bounds.right, bounds.bottom),
                (0.0, 0.0, width, logo::CAP),
                "{text}"
            );
        }
    }
}
