//! Direct2D and DirectWrite: the window's render target, the embedded Barlow
//! faces as an in-memory font collection, and the drawing calls widgets use.
//!
//! The render target works at 96 DPI, so one Direct2D unit is one device pixel
//! and the widgets' pixel rectangles are drawn as they are; sizes come scaled
//! from `pages::unit`. Glows and soft shadows need Direct2D effects, which
//! need `ID2D1DeviceContext` (Windows 8 and later); without it they are left
//! out and the rest draws the same.

use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_COMPOSITE_MODE_SOURCE_OVER,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1Shadow, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_PROPERTY_TYPE_FLOAT,
    D2D1_PROPERTY_TYPE_VECTOR4, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION,
    D2D1_SHADOW_PROP_COLOR, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Bitmap,
    ID2D1Brush, ID2D1DeviceContext, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH, DWRITE_FONT_STRETCH_CONDENSED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STRETCH_SEMI_CONDENSED, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_GRID_FIT_MODE_DISABLED, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TEXT_RANGE, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteFactory2,
    IDWriteFactory5, IDWriteFontCollection, IDWriteInMemoryFontFileLoader, IDWriteRenderingParams,
    IDWriteRenderingParams1, IDWriteTextLayout, IDWriteTextLayout1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{IUnknown, Interface, PCWSTR, Result, w};

use super::theme::Rgba;
use super::{Model, RectF, background, pages, widgets};
use crate::fonts::FONT_FILES;

/// A value of the point type the `windows` crate gives Direct2D
/// (`windows_numerics::Vector2`, the API's `D2D_POINT_2F`).
///
/// That type lives in a crate this launcher does not depend on directly, so
/// it is never named here: `T` is inferred where the point is passed, and the
/// size check below makes anything but two `f32`s a build error.
fn pt<T: Copy>(x: f32, y: f32) -> T {
    const { assert!(size_of::<T>() == size_of::<[f32; 2]>()) };
    // SAFETY: `T` is `D2D_POINT_2F` (two `f32`s, `repr(C)`), checked by size
    // above; `transmute_copy` reads it unaligned.
    unsafe { std::mem::transmute_copy(&[x, y]) }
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

/// The three faces of the design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Font {
    /// Barlow Condensed Bold: DARP and PLAY.
    Display,
    /// Barlow Semi Condensed SemiBold: headings and row labels.
    Heading,
    /// Barlow Semi Condensed Medium: everything else.
    Body,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// A family name and the face of it a role asks for.
struct Face {
    family: Vec<u16>,
    weight: DWRITE_FONT_WEIGHT,
    stretch: DWRITE_FONT_STRETCH,
}

impl Face {
    fn new(family: &str, weight: DWRITE_FONT_WEIGHT, stretch: DWRITE_FONT_STRETCH) -> Self {
        Self {
            family: family.encode_utf16().chain(Some(0)).collect(),
            weight,
            stretch,
        }
    }
}

/// DirectWrite with the design's faces: the embedded Barlow files as an
/// in-memory collection, or Bahnschrift from the system when that fails.
pub struct Text {
    factory: IDWriteFactory,
    /// The system's text settings without vertical grid fitting (see
    /// [`rendering_params`]); `None` keeps Direct2D's default.
    params: Option<IDWriteRenderingParams>,
    /// `None`: the system collection (the Bahnschrift fallback).
    collection: Option<IDWriteFontCollection>,
    /// Kept registered while the collection is in use.
    loader: Option<(IDWriteFactory5, IDWriteInMemoryFontFileLoader)>,
    faces: [Face; 3],
}

impl Text {
    pub fn new() -> Result<Self> {
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let params = rendering_params(&factory);
        if let Ok((factory5, loader, collection)) = embedded_collection(&factory) {
            // A font set's collection groups faces by typographic family: all
            // three files are "Barlow", told apart by width and weight. The
            // files' own family names are the second choice.
            let faces = [
                resolve(
                    &collection,
                    &[
                        ("Barlow", DWRITE_FONT_STRETCH_CONDENSED),
                        ("Barlow Condensed", DWRITE_FONT_STRETCH_NORMAL),
                    ],
                    DWRITE_FONT_WEIGHT_BOLD,
                ),
                resolve(
                    &collection,
                    &[
                        ("Barlow", DWRITE_FONT_STRETCH_SEMI_CONDENSED),
                        ("Barlow Semi Condensed SemiBold", DWRITE_FONT_STRETCH_NORMAL),
                    ],
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                ),
                resolve(
                    &collection,
                    &[
                        ("Barlow", DWRITE_FONT_STRETCH_SEMI_CONDENSED),
                        ("Barlow Semi Condensed Medium", DWRITE_FONT_STRETCH_NORMAL),
                    ],
                    DWRITE_FONT_WEIGHT_MEDIUM,
                ),
            ];
            if let [Some(display), Some(heading), Some(body)] = faces {
                return Ok(Self {
                    factory,
                    params,
                    collection: Some(collection),
                    loader: Some((factory5, loader)),
                    faces: [display, heading, body],
                });
            }
            unsafe {
                let _ = factory5.UnregisterFontFileLoader(&loader);
            }
        }
        Ok(Self {
            factory,
            params,
            collection: None,
            loader: None,
            faces: [
                Face::new(
                    "Bahnschrift",
                    DWRITE_FONT_WEIGHT_BOLD,
                    DWRITE_FONT_STRETCH_CONDENSED,
                ),
                Face::new(
                    "Bahnschrift",
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STRETCH_SEMI_CONDENSED,
                ),
                Face::new(
                    "Bahnschrift",
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    DWRITE_FONT_STRETCH_SEMI_CONDENSED,
                ),
            ],
        })
    }

    /// The embedded faces are in use (not the Bahnschrift fallback).
    #[cfg(test)]
    pub fn embedded(&self) -> bool {
        self.collection.is_some()
    }

    fn face(&self, font: Font) -> &Face {
        &self.faces[font as usize]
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
        let face = self.face(font);
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let format = self.factory.CreateTextFormat(
                PCWSTR(face.family.as_ptr()),
                self.collection.as_ref(),
                face.weight,
                DWRITE_FONT_STYLE_NORMAL,
                face.stretch,
                size.max(0.1),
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
        self.collection = None;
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
        let face = Face::new(family, weight, stretch);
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

/// Draws on a render target: the window's, or a glow's off-screen one.
pub struct Painter<'a> {
    rt: &'a ID2D1RenderTarget,
    /// The same target as a device context, for effects; `None` without one.
    dc: Option<&'a ID2D1DeviceContext>,
    pub text: &'a Text,
    /// Device pixels per reference unit (`pages::unit`).
    pub u: f32,
    /// One device pixel, for hairlines.
    pub px: f32,
}

impl Painter<'_> {
    fn brush(&self, c: Rgba) -> Option<ID2D1Brush> {
        unsafe { self.rt.CreateSolidColorBrush(&color(c), None) }
            .ok()
            .map(Into::into)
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
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: color(from),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: color(to),
            },
        ];
        let half = (r.w + r.h) * std::f32::consts::FRAC_1_SQRT_2 / 2.0;
        let d = half * std::f32::consts::FRAC_1_SQRT_2;
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        unsafe {
            let Ok(collection) = self.rt.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) else {
                return;
            };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: pt(cx - d, cy - d),
                endPoint: pt(cx + d, cy + d),
            };
            if let Ok(brush) = self.rt.CreateLinearGradientBrush(&props, None, &collection) {
                self.rt
                    .FillRoundedRectangle(&Self::rounded(r, radius), &brush);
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
            let ellipse = D2D1_ELLIPSE {
                point: pt(centre.0, centre.1),
                radiusX: radius,
                radiusY: radius,
            };
            unsafe { self.rt.DrawEllipse(&ellipse, &b, width, None) };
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

    pub fn measure(&self, s: &str, style: Style) -> f32 {
        self.text.measure(s, style)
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

    /// A soft glow or shadow of what `shape` draws: `shape` is drawn into an
    /// off-screen bitmap the size of the target, and each pass is a Direct2D
    /// shadow effect of it (blur `sigma` pixels, `colour`), moved down `drop`.
    /// Only the passes are drawn here, not the shape itself.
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
            layer.Clear(Some(&color(Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            })));
            shape(&Painter {
                rt: &layer,
                dc: None,
                text: self.text,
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
    /// The background for `(width, height)`.
    background: Option<(u32, u32, ID2D1Bitmap)>,
}

/// Draws the launcher window.
pub struct Renderer {
    factory: ID2D1Factory,
    text: Text,
    target: Option<Target>,
}

impl Renderer {
    pub fn new() -> Result<Self> {
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        Ok(Self {
            factory,
            text: Text::new()?,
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
        if target
            .background
            .as_ref()
            .is_none_or(|(bw, bh, _)| (*bw, *bh) != (w, h))
        {
            target.background = make_background(&target.rt, w, h)
                .ok()
                .map(|bitmap| (w, h, bitmap));
        }

        let client = RectF::new(0.0, 0.0, w as f32, h as f32);
        let widgets = pages::layout_page(model.page, client, dpi, model);
        let rt: &ID2D1RenderTarget = &target.rt;
        let result = unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&color(super::theme::rgb(super::theme::BG_END))));
            if let Some((_, _, bitmap)) = &target.background {
                rt.DrawBitmap(
                    bitmap,
                    Some(&d2d_rect(client)),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
            let painter = Painter {
                rt,
                dc: target.dc.as_ref(),
                text: &self.text,
                u: pages::unit(client, dpi),
                px: 1.0,
            };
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
            background: None,
        })
    }
}

/// The background bitmap for a `w`×`h` client area.
fn make_background(rt: &ID2D1HwndRenderTarget, w: u32, h: u32) -> Result<ID2D1Bitmap> {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The three embedded faces load into DirectWrite and each role finds the
    /// face it asks for: Condensed Bold, Semi Condensed SemiBold and Semi
    /// Condensed Medium, not a simulated weight.
    #[test]
    fn embedded_fonts_load_into_directwrite() {
        let text = Text::new().expect("DirectWrite");
        assert!(text.embedded(), "fell back to Bahnschrift");
        let collection = text.collection.as_ref().unwrap();
        for (font, weight, stretch) in [
            (
                Font::Display,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_FONT_STRETCH_CONDENSED,
            ),
            (
                Font::Heading,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STRETCH_SEMI_CONDENSED,
            ),
            (
                Font::Body,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STRETCH_SEMI_CONDENSED,
            ),
        ] {
            let face = text.face(font);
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
        assert!(text.measure("PLAY", Style::new(Font::Display, 34.0).spaced(0.04)) > 40.0);
    }

    #[test]
    fn points_are_two_floats() {
        let p: [f32; 2] = pt(1.5, -2.0);
        assert_eq!(p, [1.5, -2.0]);
    }
}
