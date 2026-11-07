//! Spike A (throwaway): glyph positions from hayro for DocuSign-style anchor tabs.
//!
//! Coordinates:
//! - `x`, `y_top`, `w`, `h`: top-left-origin points in the *displayed* page
//!   frame (crop box offset removed, `/Rotate` applied, y pointing down). This
//!   is hayro's `Page::initial_transform(true)` frame, i.e. what a viewer shows.
//! - `raw_x`, `raw_y`: the glyph's baseline origin in raw PDF user space
//!   (unrotated, y up), for the record.
//!
//! The glyph box: hayro 0.9 does not expose font-wide metrics (ascender,
//! descender, FontBBox) through its public glyph API. The box is therefore built
//! from the glyph itself, in glyph space (1000 units per em):
//! horizontally from the origin to the advance width, vertically from
//! `min(0, outline.y0)` to `max(0, outline.y1)` (ink bounds, always including
//! the baseline), mapped through the full glyph transform and taken as an
//! axis-aligned bounding box in the displayed frame.

use hayro_interpret::font::{Glyph, GlyphRun};
use hayro_interpret::kurbo::{Affine, Point, Rect, Shape};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, TransformExt, interpret_page,
};
use hayro_syntax::Pdf;

#[derive(Debug, Clone, PartialEq)]
pub struct GlyphBox {
    pub ch: String,
    pub page: u32,
    pub x: f32,
    pub y_top: f32,
    pub w: f32,
    pub h: f32,
    /// Spike addition: baseline origin in raw PDF user space (y up, unrotated).
    pub raw_x: f32,
    /// Spike addition: baseline origin in raw PDF user space (y up, unrotated).
    pub raw_y: f32,
}

/// Unicode substituted for glyphs hayro cannot map (no ToUnicode, no usable
/// glyph name). Kept as a placeholder so string offsets stay aligned.
pub const UNMAPPED: char = '\u{FFFD}';

struct Collector {
    page: u32,
    /// Displayed frame -> raw PDF user space.
    to_raw: Affine,
    out: Vec<GlyphBox>,
    /// Signature of the last recorded run, so that fill+stroke text (which
    /// hayro reports as two draw_glyph_run calls) is recorded once.
    last_run: Option<(usize, [f64; 6], [f64; 6])>,
}

impl<'a> Device<'a> for Collector {
    fn draw_path(&mut self, _: &hayro_interpret::kurbo::BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        let glyphs = run.glyphs();
        if glyphs.is_empty() {
            return;
        }
        let first = (props.transform * glyphs[0].transform()).as_coeffs();
        let last = (props.transform * glyphs[glyphs.len() - 1].transform()).as_coeffs();
        let sig = (glyphs.len(), first, last);
        if self.last_run == Some(sig) {
            return;
        }
        self.last_run = Some(sig);

        for g in glyphs {
            // props.transform = CTM (includes the page's initial transform);
            // g.transform() = text matrix * font size * 1/1000 * stretch.
            let full = props.transform * g.transform();
            let (adv, ink) = match &**g {
                Glyph::Outline(o) => {
                    let ink = o.outline().bounding_box();
                    (o.advance_width().unwrap_or(ink.x1.max(0.0) as f32) as f64, Some(ink))
                }
                Glyph::Type3(t) => (t.advance_width().unwrap_or(0.0) as f64, None),
            };
            let (y0, y1) = match ink {
                Some(r) if r.area() > 0.0 || r.height() > 0.0 => (r.y0.min(0.0), r.y1.max(0.0)),
                _ => (0.0, 0.0),
            };
            let rect = Rect::new(0.0, y0, adv, y1);
            let bbox = full.transform_rect_bbox(rect);
            let origin = full * Point::ORIGIN;
            let raw = self.to_raw * origin;
            let ch = match g.as_unicode() {
                Some(hayro_interpret::hayro_cmap::BfString::Char(c)) => c.to_string(),
                Some(hayro_interpret::hayro_cmap::BfString::String(s)) => s,
                None => UNMAPPED.to_string(),
            };
            self.out.push(GlyphBox {
                ch,
                page: self.page,
                x: bbox.x0 as f32,
                y_top: bbox.y0 as f32,
                w: bbox.width() as f32,
                h: bbox.height() as f32,
                raw_x: raw.x as f32,
                raw_y: raw.y as f32,
            });
        }
    }
}

/// Interpret every page and return one box per drawn glyph, in drawing order.
pub fn extract_glyphs(pdf: &[u8]) -> Result<Vec<GlyphBox>, String> {
    let pdf = Pdf::new(pdf.to_vec()).map_err(|e| format!("cannot load PDF: {e:?}"))?;
    let cache = InterpreterCache::new();
    let settings = InterpreterSettings::default();
    let mut out = Vec::new();
    for (i, page) in pdf.pages().iter().enumerate() {
        let initial = page.initial_transform(true).to_kurbo();
        let (w, h) = page.render_dimensions();
        let bbox = Rect::new(0.0, 0.0, w as f64, h as f64);
        let mut ctx = Context::new(initial, bbox, &cache, page.xref(), settings.clone());
        let mut dev = Collector {
            page: i as u32 + 1,
            to_raw: initial.inverse(),
            out: Vec::new(),
            last_run: None,
        };
        interpret_page(page, &mut ctx, &mut dev);
        out.extend(dev.out);
    }
    Ok(out)
}

/// Concatenate glyph text per page in drawing order and substring-search it.
/// Returns the box of the first glyph of each (non-overlapping) match.
pub fn find_anchor(glyphs: &[GlyphBox], needle: &str, case_sensitive: bool) -> Vec<GlyphBox> {
    let fold = |s: &str| if case_sensitive { s.to_string() } else { s.to_lowercase() };
    let needle = fold(needle);
    if needle.is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    let mut start = 0;
    while start < glyphs.len() {
        let page = glyphs[start].page;
        let end = glyphs[start..].iter().position(|g| g.page != page).map_or(glyphs.len(), |p| start + p);
        let page_glyphs = &glyphs[start..end];
        // text plus byte offset -> glyph index map
        let mut text = String::new();
        let mut owner: Vec<usize> = Vec::new();
        for (gi, g) in page_glyphs.iter().enumerate() {
            let f = fold(&g.ch);
            owner.extend(std::iter::repeat_n(gi, f.len()));
            text.push_str(&f);
        }
        let mut from = 0;
        while let Some(pos) = text[from..].find(&needle) {
            let at = from + pos;
            matches.push(page_glyphs[owner[at]].clone());
            from = at + needle.len();
        }
        start = end;
    }
    matches
}
