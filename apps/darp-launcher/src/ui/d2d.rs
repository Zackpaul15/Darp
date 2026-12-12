//! Direct2D and DirectWrite: the window's render target, the embedded faces
//! (Squada One, Barlow) as an in-memory font collection, the DARP and PLAY
//! letters as path geometry, and the drawing calls widgets use.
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
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_FILL_MODE_ALTERNATE, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1Shadow, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_BITMAP_PROPERTIES,
    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_GAMMA_2_2, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LINE_JOIN_ROUND, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_PROPERTY_TYPE_FLOAT, D2D1_PROPERTY_TYPE_VECTOR4,
    D2D1_QUADRATIC_BEZIER_SEGMENT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION,
    D2D1_SHADOW_PROP_COLOR, D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Brush, ID2D1DeviceContext, ID2D1Factory,
    ID2D1HwndRenderTarget, ID2D1PathGeometry, ID2D1RenderTarget, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH, DWRITE_FONT_STRETCH_CONDENSED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STRETCH_SEMI_CONDENSED, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_GRID_FIT_MODE_DISABLED, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TEXT_RANGE, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteFactory2,
    IDWriteFactory5, IDWriteFontCollection, IDWriteInMemoryFontFileLoader, IDWriteRenderingParams,
    IDWriteRenderingParams1, IDWriteTextFormat, IDWriteTextLayout, IDWriteTextLayout1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{IUnknown, Interface, PCWSTR, Result, w};

use super::picture::{self, Image};
use super::theme::{self as t, Rgba};
use super::{Model, RectF, background, logo, pages, widgets};
use crate::fonts::FONT_FILES;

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

fn color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

fn d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

/// The two faces of the design (ruling R31). DARP and PLAY are not set in a
/// face: they are drawn letters ([`logo`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Font {
    /// Squada One: display text (tab names, box headings, row labels, button
    /// labels, the notice's title).
    Display,
    /// Barlow Semi Condensed Medium: sentences and values.
    Body,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    Start,
    Center,
    End,
}

/// How a line of text is set: face, size in pixels, alignment in its box,
/// and letter spacing in em.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub font: Font,
    pub size: f32,
    pub align: Align,
    pub spacing: f32,
}

impl Style {
    /// `font` at `size`, aligned to the start, letters not spaced.
    pub fn new(font: Font, size: f32) -> Self {
        Self {
            font,
            size,
            align: Align::Start,
            spacing: 0.0,
        }
    }

    pub fn align(self, align: Align) -> Self {
        Self { align, ..self }
    }

    /// Letters spaced by `em` times the size.
    pub fn spaced(self, em: f32) -> Self {
        Self {
            spacing: em,
            ..self
        }
    }
}

/// A family name and the face of it a role asks for, in the collection that
/// has it.
struct Face {
    family: Vec<u16>,
    weight: DWRITE_FONT_WEIGHT,
    stretch: DWRITE_FONT_STRETCH,
    /// `None`: the system's fonts (the Bahnschrift fallback).
    collection: Option<IDWriteFontCollection>,
}

impl Face {
    fn new(
        family: &str,
        weight: DWRITE_FONT_WEIGHT,
        stretch: DWRITE_FONT_STRETCH,
        collection: Option<IDWriteFontCollection>,
    ) -> Self {
        Self {
            family: family.encode_utf16().chain(Some(0)).collect(),
            weight,
            stretch,
            collection,
        }
    }
}

/// Text formats kept at most. Sizes follow the window above the reference
/// size, so the cache is emptied when it grows past this.
const MAX_FORMATS: usize = 64;

/// DirectWrite with the design's faces: the embedded files as an in-memory
/// collection; a face not found there is Bahnschrift from the system.
pub struct Text {
    factory: IDWriteFactory,
    /// The system's text settings without vertical grid fitting (see
    /// [`rendering_params`]); `None` keeps Direct2D's default.
    params: Option<IDWriteRenderingParams>,
    /// Kept registered while a face uses the embedded collection.
    loader: Option<(IDWriteFactory5, IDWriteInMemoryFontFileLoader)>,
    /// [`Font::Display`], [`Font::Body`].
    faces: [Face; 2],
    /// Text formats by face, size (its bits) and alignment.
    formats: RefCell<HashMap<(Font, u32, Align), IDWriteTextFormat>>,
}

impl Text {
    pub fn new() -> Result<Self> {
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let params = rendering_params(&factory);
        let embedded = embedded_collection(&factory).ok();
        let collection = embedded.as_ref().map(|(_, _, c)| c);
        // Squada One has one face, Regular (400); no bold is made up for it.
        let display = collection
            .and_then(|c| {
                resolve(
                    c,
                    &[("Squada One", DWRITE_FONT_STRETCH_NORMAL)],
                    DWRITE_FONT_WEIGHT_NORMAL,
                )
            })
            .unwrap_or_else(|| {
                Face::new(
                    "Bahnschrift",
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STRETCH_CONDENSED,
                    None,
                )
            });
        // A font set's collection groups faces by typographic family: the
        // Barlow files are all "Barlow", told apart by width and weight. The
        // file's own family name is the second choice.
        let body = collection
            .and_then(|c| {
                resolve(
                    c,
                    &[
                        ("Barlow", DWRITE_FONT_STRETCH_SEMI_CONDENSED),
                        ("Barlow Semi Condensed Medium", DWRITE_FONT_STRETCH_NORMAL),
                    ],
                    DWRITE_FONT_WEIGHT_MEDIUM,
                )
            })
            .unwrap_or_else(|| {
                Face::new(
                    "Bahnschrift",
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    DWRITE_FONT_STRETCH_SEMI_CONDENSED,
                    None,
                )
            });
        let faces = [display, body];
        let loader = match embedded {
            Some((factory5, loader, _)) => {
                if faces.iter().any(|f| f.collection.is_some()) {
                    Some((factory5, loader))
                } else {
                    unsafe {
                        let _ = factory5.UnregisterFontFileLoader(&loader);
                    }
                    None
                }
            }
            None => None,
        };
        Ok(Self {
            factory,
            params,
            loader,
            faces,
            formats: RefCell::new(HashMap::new()),
        })
    }

    fn face(&self, font: Font) -> &Face {
        &self.faces[font as usize]
    }

    /// The text format for `font` at `size`, aligned by `align`: one line,
    /// centred vertically, cut with an ellipsis. Made once and kept.
    fn format(&self, font: Font, size: f32, align: Align) -> Result<IDWriteTextFormat> {
        let size = size.max(0.1);
        let key = (font, size.to_bits(), align);
        if let Some(format) = self.formats.borrow().get(&key) {
            return Ok(format.clone());
        }
        let face = self.face(font);
        let format = unsafe {
            let format = self.factory.CreateTextFormat(
                PCWSTR(face.family.as_ptr()),
                face.collection.as_ref(),
                face.weight,
                DWRITE_FONT_STYLE_NORMAL,
                face.stretch,
                size,
                w!("en-us"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetTextAlignment(text_alignment(align))?;
            let sign = self.factory.CreateEllipsisTrimmingSign(&format)?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            format.SetTrimming(&trimming, &sign)?;
            format
        };
        let mut formats = self.formats.borrow_mut();
        if formats.len() >= MAX_FORMATS {
            formats.clear();
        }
        formats.insert(key, format.clone());
        Ok(format)
    }

    /// One line of `s` in a `max_w`×`max_h` box, set in `style`: centred
    /// vertically, cut with an ellipsis when too long.
    fn layout(&self, s: &str, style: Style, max_w: f32, max_h: f32) -> Result<IDWriteTextLayout> {
        let Style {
            font,
            size,
            align,
            spacing,
        } = style;
        let format = self.format(font, size, align)?;
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let layout =
                self.factory
                    .CreateTextLayout(&wide, &format, max_w.max(0.0), max_h.max(0.0))?;
            if spacing != 0.0
                && let Ok(spaced) = layout.cast::<IDWriteTextLayout1>()
            {
                // Half before and half after each letter, so centring stays true.
                let half = spacing * size / 2.0;
                spaced.SetCharacterSpacing(
                    half,
                    half,
                    0.0,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: wide.len() as u32,
                    },
                )?;
            }
            Ok(layout)
        }
    }

    /// The width `s` takes on one line.
    pub fn measure(&self, s: &str, style: Style) -> f32 {
        let Ok(layout) = self.layout(s, style.align(Align::Start), 100_000.0, 1_000.0) else {
            return 0.0;
        };
        let mut metrics = DWRITE_TEXT_METRICS::default();
        match unsafe { layout.GetMetrics(&mut metrics) } {
            Ok(()) => metrics.widthIncludingTrailingWhitespace,
            Err(_) => 0.0,
        }
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        // Everything that can use the loader goes first.
        self.formats.get_mut().clear();
        for face in &mut self.faces {
            face.collection = None;
        }
        if let Some((factory, loader)) = &self.loader {
            unsafe {
                let _ = factory.UnregisterFontFileLoader(loader);
            }
        }
    }
}

/// The system's text rendering settings (gamma, contrast, ClearType level,
/// pixel layout) with natural symmetric rendering and no grid fitting.
///
/// With the default grid fitting, small Barlow text at 100 % loses the dots of
/// `i` (snapped into the stem: "Not lnstalled", "bullds").
fn rendering_params(factory: &IDWriteFactory) -> Option<IDWriteRenderingParams> {
    unsafe {
        let system = factory.CreateRenderingParams().ok()?;
        let grayscale_contrast = system
            .cast::<IDWriteRenderingParams1>()
            .map_or(system.GetEnhancedContrast(), |p| {
                p.GetGrayscaleEnhancedContrast()
            });
        factory
            .cast::<IDWriteFactory2>()
            .ok()?
            .CreateCustomRenderingParams(
                system.GetGamma(),
                system.GetEnhancedContrast(),
                grayscale_contrast,
                system.GetClearTypeLevel(),
                system.GetPixelGeometry(),
                DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                DWRITE_GRID_FIT_MODE_DISABLED,
            )
            .ok()?
            .cast()
            .ok()
    }
}

fn text_alignment(align: Align) -> DWRITE_TEXT_ALIGNMENT {
    match align {
        Align::Start => DWRITE_TEXT_ALIGNMENT_LEADING,
        Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
        Align::End => DWRITE_TEXT_ALIGNMENT_TRAILING,
    }
}

/// `FONT_FILES` as a DirectWrite collection of its own, through an in-memory
/// font file loader (DirectWrite keeps its own copy of the bytes).
fn embedded_collection(
    factory: &IDWriteFactory,
) -> Result<(
    IDWriteFactory5,
    IDWriteInMemoryFontFileLoader,
    IDWriteFontCollection,
)> {
    let factory5: IDWriteFactory5 = factory.cast()?;
    unsafe {
        let loader = factory5.CreateInMemoryFontFileLoader()?;
        factory5.RegisterFontFileLoader(&loader)?;
        let built = (|| -> Result<IDWriteFontCollection> {
            let builder = factory5.CreateFontSetBuilder()?;
            for (_, bytes) in FONT_FILES {
                let file = loader.CreateInMemoryFontFileReference(
                    &factory5,
                    bytes.as_ptr().cast(),
                    bytes.len() as u32,
                    None::<&IUnknown>,
                )?;
                builder.AddFontFile(&file)?;
            }
            let set = builder.CreateFontSet()?;
            factory5.CreateFontCollectionFromFontSet(&set)?.cast()
        })();
        match built {
            Ok(collection) => Ok((factory5, loader, collection)),
            Err(e) => {
                let _ = factory5.UnregisterFontFileLoader(&loader);
                Err(e)
            }
        }
    }
}

/// The first of `candidates` (family, width) whose family `collection` has
/// and whose best match at `weight` is that very face: that weight and
/// width, drawn as designed (no simulated bold).
fn resolve(
    collection: &IDWriteFontCollection,
    candidates: &[(&str, DWRITE_FONT_STRETCH)],
    weight: DWRITE_FONT_WEIGHT,
) -> Option<Face> {
    candidates.iter().find_map(|&(family, stretch)| {
        let face = Face::new(family, weight, stretch, Some(collection.clone()));
        let mut index = 0;
        let mut exists = Default::default();
        unsafe {
            collection
                .FindFamilyName(PCWSTR(face.family.as_ptr()), &mut index, &mut exists)
                .ok()?;
            if !exists.as_bool() {
                return None;
            }
            let found = collection
                .GetFontFamily(index)
                .ok()?
                .GetFirstMatchingFont(weight, stretch, DWRITE_FONT_STYLE_NORMAL)
                .ok()?;
            let exact = found.GetWeight() == weight
                && (stretch == DWRITE_FONT_STRETCH_NORMAL || found.GetStretch() == stretch)
                && found.GetSimulations().0 == 0;
            exact.then_some(face)
        }
    })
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
type Brushes = RefCell<HashMap<[u32; 4], ID2D1Brush>>;

/// Draws on a render target: the window's, or an off-screen one.
pub struct Painter<'a> {
    rt: &'a ID2D1RenderTarget,
    /// The same target as a device context, for effects; `None` without one.
    dc: Option<&'a ID2D1DeviceContext>,
    pub text: &'a Text,
    /// `rt`'s solid brushes.
    brushes: &'a Brushes,
    /// `None` when the letters could not be made: DARP and PLAY are then set
    /// in the display face.
    logos: Option<&'a Logos>,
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
    fn bitmap(&self, bitmap: &ID2D1Bitmap, dest: RectF) {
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

/// What a backdrop was drawn for: the client size, the unit, and the parts
/// of the layout it shows (`widgets::backdrop_parts`).
#[derive(Clone, Debug, PartialEq)]
struct BackdropKey {
    w: u32,
    h: u32,
    u: f32,
    parts: Vec<(widgets::WidgetId, RectF)>,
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

    /// The window's client area changed size.
    pub fn resize(&mut self, width: u32, height: u32) {
        if let Some(target) = &self.target {
            let size = D2D_SIZE_U { width, height };
            if unsafe { target.rt.Resize(&size) }.is_err() {
                self.target = None;
            }
        }
    }

    /// Paints `model`'s page into `hwnd` as for `dpi`.
    pub fn paint(&mut self, hwnd: HWND, model: &Model, dpi: f32) -> Painted {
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
        let u = pages::unit(client, dpi);
        let widgets = pages::layout_page(model.page, client, dpi, model);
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

/// The backdrop drawn into an off-screen bitmap of the window's size, made
/// with (and usable on) the window's target; `None` when that fails.
fn backdrop(
    window: &Painter,
    picture: Option<(&ID2D1Bitmap, (u32, u32))>,
    widgets: &[widgets::Widget],
    client: RectF,
) -> Option<ID2D1Bitmap> {
    unsafe {
        let layer = window
            .rt
            .CreateCompatibleRenderTarget(
                None,
                None,
                None,
                D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
            )
            .ok()?;
        let dc = layer.cast::<ID2D1DeviceContext>().ok();
        let brushes = Brushes::default();
        layer.BeginDraw();
        layer.Clear(Some(&color(t::rgb(t::BG_END))));
        draw_backdrop(
            &Painter {
                rt: &layer,
                dc: dc.as_ref(),
                text: window.text,
                brushes: &brushes,
                logos: window.logos,
                u: window.u,
                px: window.px,
            },
            picture,
            widgets,
            client,
        );
        layer.EndDraw(None, None).ok()?;
        layer.GetBitmap().ok()
    }
}

/// What lies under the widgets: the picture covering the window under its
/// tint, or without it the purple gradient; then the column, the glass
/// boxes' shadows and Play's glow (`widgets::draw_backdrop`).
fn draw_backdrop(
    p: &Painter,
    picture: Option<(&ID2D1Bitmap, (u32, u32))>,
    widgets: &[widgets::Widget],
    client: RectF,
) {
    match picture {
        Some((bitmap, (iw, ih))) => {
            p.bitmap(bitmap, picture::cover_rect(iw as f32, ih as f32, client));
            let stops = t::TINT_STOPS.map(|(at, alpha)| (at, t::rgba(t::TINT, alpha)));
            p.gradient_across(client, &stops);
        }
        None => {
            let (w, h) = (client.w as u32, client.h as u32);
            if let Ok(bitmap) = gradient_bitmap(p.rt, w, h) {
                unsafe {
                    p.rt.DrawBitmap(
                        &bitmap,
                        Some(&d2d_rect(client)),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                        None,
                    )
                };
            }
        }
    }
    widgets::draw_backdrop(p, widgets);
}

/// The fallback background (`background::pixels`) for a `w`×`h` client area.
fn gradient_bitmap(rt: &ID2D1RenderTarget, w: u32, h: u32) -> Result<ID2D1Bitmap> {
    let pixels = background::pixels(w, h);
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: w,
                height: h,
            },
            Some(pixels.as_ptr().cast()),
            w * 4,
            &props,
        )
    }
}

/// The decoded picture as a bitmap of `rt`.
fn picture_bitmap(rt: &ID2D1RenderTarget, image: &Image) -> Result<ID2D1Bitmap> {
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: image.width,
                height: image.height,
            },
            Some(image.pixels.as_ptr().cast()),
            image.width * 4,
            &props,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The embedded faces load into DirectWrite and each role finds the face
    /// it asks for: Squada One Regular and Barlow Semi Condensed Medium, not
    /// a simulated weight.
    #[test]
    fn embedded_fonts_load_into_directwrite() {
        let text = Text::new().expect("DirectWrite");
        for (font, family, weight, stretch) in [
            (
                Font::Display,
                "Squada One",
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
            ),
            (
                Font::Body,
                "Barlow",
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STRETCH_SEMI_CONDENSED,
            ),
        ] {
            let face = text.face(font);
            let collection = face
                .collection
                .as_ref()
                .unwrap_or_else(|| panic!("{font:?} fell back to Bahnschrift"));
            assert_eq!(
                String::from_utf16_lossy(&face.family[..face.family.len() - 1]),
                family
            );
            let mut index = 0;
            let mut exists = Default::default();
            unsafe {
                collection
                    .FindFamilyName(PCWSTR(face.family.as_ptr()), &mut index, &mut exists)
                    .unwrap();
                assert!(exists.as_bool());
                let found = collection
                    .GetFontFamily(index)
                    .unwrap()
                    .GetFirstMatchingFont(face.weight, face.stretch, DWRITE_FONT_STYLE_NORMAL)
                    .unwrap();
                assert_eq!(found.GetWeight(), weight, "{font:?}");
                assert_eq!(found.GetStretch(), stretch, "{font:?}");
                assert_eq!(found.GetSimulations().0, 0, "{font:?} is simulated");
            }
        }
        let style = Style::new(Font::Display, 15.0);
        assert!(text.measure("Game settings", style) > 40.0);
        // The format is made once and kept.
        text.measure("Tools", style);
        assert_eq!(text.formats.borrow().len(), 1);
    }

    /// Every small button's label fits `theme::CHIP_W` with 10 units each
    /// side (the layout gives buttons that fixed width).
    #[test]
    fn chip_labels_fit_their_width() {
        let text = Text::new().expect("DirectWrite");
        let style = Style::new(Font::Display, t::CHIP_SIZE);
        for button in widgets::ButtonId::ALL {
            let w = text.measure(button.label(), style);
            assert!(w > 10.0, "{button:?} measured {w}");
            assert!(w + 20.0 <= t::CHIP_W, "{button:?} is {w} wide");
        }
    }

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
