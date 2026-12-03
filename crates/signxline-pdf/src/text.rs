use hayro_font::UNITS_PER_EM;
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::kurbo::{self, Affine, BezPath, Shape};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, RenderContent, SoftMask, TransformExt, font,
    interpret_page,
};
use hayro_syntax::Pdf;

use crate::ascent::FontIndex;
use crate::{PdfError, Point, Rect};

/// Stands for a glyph that has no known text or no usable position.
const UNMAPPED: char = char::REPLACEMENT_CHARACTER;

/// The text of a page, in the order it is drawn. Annotations and form-field
/// values aren't part of it, hidden text is.
#[derive(Debug, Clone, PartialEq)]
pub struct PageText {
    /// Starts at 1.
    pub page: u32,
    pub glyphs: Vec<Glyph>,
}

/// A glyph, which can stand for several characters.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    /// U+FFFD when the document doesn't say what the glyph means. Also U+FFFD,
    /// with all of `bounds` zero, when its position isn't finite.
    pub text: String,
    /// From the glyph's origin to its advance, and over the height of its ink,
    /// always including the baseline. A Type 3 glyph has no height.
    pub bounds: Rect,
}

impl From<RawGlyph> for Glyph {
    fn from(glyph: RawGlyph) -> Self {
        Glyph {
            text: glyph.text,
            bounds: glyph.bounds,
        }
    }
}

/// A glyph as the rest of the crate uses it.
#[derive(Debug)]
pub(crate) struct RawGlyph {
    pub(crate) text: String,
    pub(crate) bounds: Rect,
    /// Like `bounds`, but up to the font's ascent instead of the top of the
    /// ink. Equal to `bounds` when the ascent isn't known.
    #[cfg_attr(not(test), expect(dead_code, reason = "used from Task 5"))]
    pub(crate) anchor_bounds: Rect,
    /// The origin in the displayed page. `None` if it has no usable position.
    #[cfg_attr(not(test), expect(dead_code, reason = "used from Task 5"))]
    pub(crate) origin: Option<Point>,
}

/// What may be extracted from one document.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) glyphs: usize,
    /// The text of all glyphs in UTF-8.
    pub(crate) text_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            glyphs: 2_000_000,
            text_bytes: 16 * 1024 * 1024,
        }
    }
}

/// How pages are interpreted. The ascents are looked up with the same fonts.
pub(crate) fn settings() -> InterpreterSettings {
    InterpreterSettings {
        render_content: RenderContent::PAGE,
        ..Default::default()
    }
}

/// Returns the glyphs of each page, or `TooComplex` when the document has more
/// than the limits allow. The result is never cut short. The ascents aren't
/// looked up.
pub(crate) fn extract(pdf: &Pdf, limits: Limits) -> Result<Vec<Vec<RawGlyph>>, PdfError> {
    extract_with(pdf, limits, None)
}

/// Like [`extract`], and looks up the ascents in the fonts of the document.
pub(crate) fn extract_with(
    pdf: &Pdf,
    limits: Limits,
    fonts: Option<FontIndex<'_>>,
) -> Result<Vec<Vec<RawGlyph>>, PdfError> {
    let cache = InterpreterCache::new();
    let settings = settings();
    let mut collector = Collector {
        glyphs: Vec::new(),
        fonts,
        last_fill: None,
        left: limits,
        limit_reached: false,
    };
    let mut pages = Vec::new();
    for page in pdf.pages().iter() {
        let (width, height) = page.render_dimensions();
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            kurbo::Rect::new(0.0, 0.0, width.into(), height.into()),
            &cache,
            page.xref(),
            settings.clone(),
        );
        collector.last_fill = None;
        interpret_page(page, &mut context, &mut collector);
        if collector.limit_reached {
            return Err(PdfError::TooComplex);
        }
        pages.push(std::mem::take(&mut collector.glyphs));
    }
    Ok(pages)
}

/// The character code and the bits of the transform of a drawn glyph.
type Placement = (u32, [u64; 6]);

fn placements(run: &font::GlyphRun<'_, '_>, transform: Affine) -> impl Iterator<Item = Placement> {
    run.glyphs().iter().map(move |glyph| {
        let coefficients = (transform * glyph.transform()).as_coeffs();
        (glyph.char_code(), coefficients.map(f64::to_bits))
    })
}

/// Records the glyphs of a page and ignores everything else that is drawn.
struct Collector<'f> {
    glyphs: Vec<RawGlyph>,
    /// `None` if the ascents aren't needed.
    fonts: Option<FontIndex<'f>>,
    /// The run drawn last on this page, if it was filled.
    last_fill: Option<Vec<Placement>>,
    /// What is left of the document's limits.
    left: Limits,
    limit_reached: bool,
}

impl Collector<'_> {
    /// Returns `None` when the glyph exceeds a limit.
    fn record(&mut self, glyph: &font::Glyph<'_>, transform: Affine) -> Option<()> {
        let text = match glyph.as_unicode() {
            Some(BfString::Char(character)) => character.into(),
            Some(BfString::String(text)) => text,
            None => String::from(UNMAPPED),
        };
        self.left = Limits {
            glyphs: self.left.glyphs.checked_sub(1)?,
            text_bytes: self.left.text_bytes.checked_sub(text.len())?,
        };
        let glyph_box = glyph_box(glyph);
        let raw = match displayed(glyph_box, transform) {
            Some(bounds) => {
                let origin = transform * kurbo::Point::ORIGIN;
                let anchor_box = self.anchor_box(glyph, glyph_box);
                let anchor_bounds = anchor_box.and_then(|anchor| displayed(anchor, transform));
                RawGlyph {
                    text,
                    bounds,
                    anchor_bounds: anchor_bounds.unwrap_or(bounds),
                    origin: Some(Point {
                        x: origin.x,
                        y: origin.y,
                    }),
                }
            }
            // It can't be placed on the page, so it must not match an anchor.
            // It stays in the list to keep the text around it apart.
            None => {
                let empty = Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 0.0,
                    height: 0.0,
                };
                RawGlyph {
                    text: String::from(UNMAPPED),
                    bounds: empty,
                    anchor_bounds: empty,
                    origin: None,
                }
            }
        };
        self.glyphs.push(raw);
        Some(())
    }

    /// The box of a glyph with the font's ascent as its top, if it is known.
    fn anchor_box(
        &mut self,
        glyph: &font::Glyph<'_>,
        glyph_box: kurbo::Rect,
    ) -> Option<kurbo::Rect> {
        let fonts = self.fonts.as_mut()?;
        let font::Glyph::Outline(glyph) = glyph else {
            return None;
        };
        let key = glyph.identifier().cache_key();
        let ascent = fonts.ascent(key, glyph.char_code())?;
        Some(kurbo::Rect {
            y1: ascent * f64::from(UNITS_PER_EM),
            ..glyph_box
        })
    }
}

/// The box of a glyph in glyph units, with y pointing up.
fn glyph_box(glyph: &font::Glyph<'_>) -> kurbo::Rect {
    let (advance, ink) = match glyph {
        font::Glyph::Outline(glyph) => (glyph.advance_width(), glyph.outline().bounding_box()),
        font::Glyph::Type3(glyph) => (glyph.advance_width(), kurbo::Rect::ZERO),
    };
    // Without a width, hayro doesn't advance either.
    let advance = f64::from(advance.unwrap_or(0.0));
    kurbo::Rect::new(0.0, ink.y0.min(0.0), advance, ink.y1.max(0.0))
}

/// The box around a glyph's box in the displayed page, or `None` if it isn't
/// finite.
fn displayed(glyph_box: kurbo::Rect, transform: Affine) -> Option<Rect> {
    if !transform.is_finite() {
        return None;
    }
    let displayed = transform.transform_rect_bbox(glyph_box);
    let rect = Rect {
        x: displayed.x0,
        y: displayed.y0,
        width: displayed.width(),
        height: displayed.height(),
    };
    [rect.x, rect.y, rect.width, rect.height]
        .iter()
        .all(|value| value.is_finite())
        .then_some(rect)
}

impl<'a> Device<'a> for Collector<'_> {
    fn draw_glyph_run(
        &mut self,
        run: &font::GlyphRun<'_, 'a>,
        props: DrawProps<'a>,
        mode: &DrawMode,
    ) {
        if self.limit_reached {
            return;
        }
        // hayro draws fill-and-stroke text as a filled and then a stroked run.
        let last_fill = self.last_fill.take();
        if matches!(mode, DrawMode::Stroke(_))
            && last_fill.is_some_and(|fill| placements(run, props.transform).eq(fill))
        {
            return;
        }
        if matches!(mode, DrawMode::Fill(_)) {
            self.last_fill = Some(placements(run, props.transform).collect());
        }
        for glyph in run.glyphs() {
            let transform = props.transform * glyph.transform();
            if self.record(glyph, transform).is_none() {
                self.limit_reached = true;
                return;
            }
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common;

    fn page(content: &str) -> common::Page {
        common::Page {
            content: content.into(),
            ..Default::default()
        }
    }

    fn open(doc: lopdf::Document) -> Pdf {
        Pdf::new(common::save_classic(doc)).expect("the file must open")
    }

    /// The number of glyphs on each page.
    fn count(pdf: &Pdf, limits: Limits) -> Result<Vec<usize>, PdfError> {
        extract(pdf, limits).map(|pages| pages.iter().map(Vec::len).collect())
    }

    #[test]
    fn offset_page_origins_in_all_rotations() {
        let table = [
            (0, 100.0, 152.0),
            (90, 640.0, 100.0),
            (180, 512.0, 640.0),
            (270, 152.0, 512.0),
        ];
        for (rotate, x, y) in table {
            let page = common::Page {
                media_box: [0.0, 0.0, 700.0, 900.0],
                crop_box: Some([50.0, 60.0, 662.0, 852.0]),
                rotate: Some(rotate),
                ..page("BT /F1 12 Tf 150 700 Td (/sn1/) Tj ET")
            };
            let pdf = open(common::document(&[page]));
            let pages = extract(&pdf, Limits::default()).expect("the text");
            let origin = pages[0][0].origin.expect("an origin");
            assert!(
                (origin.x - x).abs() < 0.01 && (origin.y - y).abs() < 0.01,
                "{origin:?} at {rotate} degrees"
            );
        }
    }

    #[test]
    fn glyph_limit_is_an_error() {
        let limits = |glyphs| Limits {
            glyphs,
            ..Default::default()
        };
        let eleven = page("BT /F1 12 Tf 100 700 Td (abcdefghijk) Tj ET");
        let one_page = open(common::document(&[eleven]));
        assert_eq!(count(&one_page, limits(10)), Err(PdfError::TooComplex));
        assert_eq!(count(&one_page, limits(11)), Ok(vec![11]));

        // The limit is for the document, not for each page.
        let two_pages = open(common::document(&[
            page("BT /F1 12 Tf 100 700 Td (abcdef) Tj ET"),
            page("BT /F1 12 Tf 100 700 Td (ghijk) Tj ET"),
        ]));
        assert_eq!(count(&two_pages, limits(10)), Err(PdfError::TooComplex));
        assert_eq!(count(&two_pages, limits(11)), Ok(vec![6, 5]));
    }

    #[test]
    fn text_size_limit_is_an_error() {
        let limits = |text_bytes| Limits {
            text_bytes,
            ..Default::default()
        };
        let content = "BT /F2 12 Tf 100 700 Td (AAAAAAAAAAA) Tj ET";
        let mut doc = common::document(&[page(content)]);
        let mut font = common::helvetica();
        font.set(
            "ToUnicode",
            common::add_to_unicode(&mut doc, "41", &"x".repeat(100)),
        );
        common::add_resource(&mut doc, 1, "Font", "F2", font);
        let pdf = open(doc);
        assert_eq!(count(&pdf, limits(1000)), Err(PdfError::TooComplex));
        assert_eq!(count(&pdf, limits(1100)), Ok(vec![11]));
    }
}
