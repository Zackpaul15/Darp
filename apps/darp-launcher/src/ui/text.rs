//! DirectWrite: the embedded faces (Squada One, Barlow) as an in-memory font
//! collection, with Bahnschrift from the system when a face is not found;
//! text formats kept per face, size and alignment; one-line layouts and
//! measuring for the painter (`d2d::Painter`). Digits in display text are
//! set in the body face (ruling R44).

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH, DWRITE_FONT_STRETCH_CONDENSED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STRETCH_SEMI_CONDENSED, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_GRID_FIT_MODE_DISABLED, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteFactory2, IDWriteFactory5, IDWriteFontCollection,
    IDWriteInMemoryFontFileLoader, IDWriteRenderingParams, IDWriteRenderingParams1,
    IDWriteTextFormat, IDWriteTextLayout, IDWriteTextLayout1,
};
use windows::core::{IUnknown, Interface, PCWSTR, Result, w};

use crate::fonts::FONT_FILES;

/// The two faces of the design (ruling R31). DARP and PLAY are not set in a
/// face: they are drawn letters (`logo`).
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
    pub(super) params: Option<IDWriteRenderingParams>,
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
    /// vertically, cut with an ellipsis when too long. Display text has its
    /// digits in the body face ([`digit_runs`]).
    pub(super) fn layout(
        &self,
        s: &str,
        style: Style,
        max_w: f32,
        max_h: f32,
    ) -> Result<IDWriteTextLayout> {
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
            if font == Font::Display {
                // Squada One's 1 and 0 read as I and O: digits are set in
                // the body face, at the same size, on the same baseline.
                let body = self.face(Font::Body);
                for (start, length) in digit_runs(&wide) {
                    let range = DWRITE_TEXT_RANGE {
                        startPosition: start,
                        length,
                    };
                    layout.SetFontCollection(body.collection.as_ref(), range)?;
                    layout.SetFontFamilyName(PCWSTR(body.family.as_ptr()), range)?;
                    layout.SetFontWeight(body.weight, range)?;
                    layout.SetFontStretch(body.stretch, range)?;
                }
            }
            Ok(layout)
        }
    }

    /// `s` on as many lines as it needs in a `max_w`×`max_h` box, set in
    /// `style`: words wrapped, from the top. Lines past the box overflow it
    /// (the caller clips).
    pub(super) fn paragraph(
        &self,
        s: &str,
        style: Style,
        max_w: f32,
        max_h: f32,
    ) -> Result<IDWriteTextLayout> {
        let layout = self.layout(s, style, max_w, max_h)?;
        unsafe {
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
        }
        Ok(layout)
    }

    /// The height a laid-out text takes.
    pub(super) fn height(layout: &IDWriteTextLayout) -> f32 {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        match unsafe { layout.GetMetrics(&mut metrics) } {
            Ok(()) => metrics.height,
            Err(_) => 0.0,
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

/// The runs of ASCII digits in `wide` (UTF-16), as (start, length) in code
/// units. Squada One's `1` and `0` read as `I` and `O` ("HDRIO"), so display
/// text draws these runs in the body face (ruling R44).
pub(super) fn digit_runs(wide: &[u16]) -> Vec<(u32, u32)> {
    let is_digit = |c: u16| (u16::from(b'0')..=u16::from(b'9')).contains(&c);
    let mut runs = Vec::new();
    let mut start = None;
    for (i, &c) in wide.iter().enumerate() {
        match (is_digit(c), start) {
            (true, None) => start = Some(i),
            (false, Some(from)) => {
                runs.push((from as u32, (i - from) as u32));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        runs.push((from as u32, (wide.len() - from) as u32));
    }
    runs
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::widgets;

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

    /// Runs of ASCII digits, counted in UTF-16 code units; other digits
    /// (superscripts, full-width) are not runs.
    #[test]
    fn digit_runs_find_each_run_of_ascii_digits() {
        let runs = |s: &str| digit_runs(&s.encode_utf16().collect::<Vec<_>>());
        assert_eq!(runs(""), vec![]);
        assert_eq!(runs("Frame generation"), vec![]);
        assert_eq!(runs("HDR10 output"), vec![(3, 2)]);
        assert_eq!(runs("4K 60 fps 120"), vec![(0, 1), (3, 2), (10, 3)]);
        assert_eq!(runs("2560x1440"), vec![(0, 4), (5, 4)]);
        assert_eq!(runs("r\u{E9}glage 2"), vec![(8, 1)]);
        // An emoji is two code units: the run after it starts at 3.
        assert_eq!(runs("\u{1F3AE}x9"), vec![(3, 1)]);
        assert_eq!(runs("x\u{B2} \u{FF11}"), vec![]);
    }

    /// Display text sets its digits in the body face, at the same size; the
    /// letters keep the display face. Body text is left as it is.
    #[test]
    fn display_digits_are_set_in_the_body_face() {
        let text = Text::new().expect("DirectWrite");
        let family_at = |layout: &IDWriteTextLayout, at: u32| {
            let mut name = [0u16; 64];
            let mut size = 0.0f32;
            unsafe {
                layout
                    .GetFontFamilyName(at, &mut name, None)
                    .expect("family name");
                layout.GetFontSize(at, &mut size, None).expect("size");
            }
            let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            (String::from_utf16_lossy(&name[..end]), size)
        };
        let display = text
            .layout("HDR10 OUTPUT", Style::new(Font::Display, 15.0), 400.0, 40.0)
            .expect("layout");
        assert_eq!(family_at(&display, 0), ("Squada One".to_owned(), 15.0));
        assert_eq!(family_at(&display, 3), ("Barlow".to_owned(), 15.0));
        assert_eq!(family_at(&display, 4), ("Barlow".to_owned(), 15.0));
        assert_eq!(family_at(&display, 5), ("Squada One".to_owned(), 15.0));
        let body = text
            .layout("HDR10 output", Style::new(Font::Body, 13.0), 400.0, 40.0)
            .expect("layout");
        assert_eq!(family_at(&body, 3), ("Barlow".to_owned(), 13.0));
        assert_eq!(family_at(&body, 0), ("Barlow".to_owned(), 13.0));
    }

    /// Every small button's label fits its width (`ButtonId::width`, which
    /// the layout gives it) with 10 units each side.
    #[test]
    fn chip_labels_fit_their_width() {
        let text = Text::new().expect("DirectWrite");
        for button in widgets::ButtonId::ALL {
            let mut style = Style::new(Font::Display, button.text_size());
            if button.primary() {
                style = style.spaced(0.04);
            }
            let w = text.measure(button.label(), style);
            assert!(w > 10.0, "{button:?} measured {w}");
            assert!(w + 20.0 <= button.width(), "{button:?} is {w} wide");
        }
    }
}
