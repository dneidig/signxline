//! Spike A tests: anchor text positions from hayro glyph runs.
//!
//! Every fixture is built here with lopdf: US Letter pages (612x792), a
//! standard-14 Helvetica `/F1` (no embedded font, no ToUnicode), text placed
//! with `BT /F1 12 Tf <x> <y> Td (<text>) Tj ET`.

use anchors::{extract_glyphs, find_anchor};
use lopdf::{Document, Object, Stream, dictionary};

/// One page: (page number, page /Rotate, raw content stream).
struct PageSpec {
    rotate: i64,
    content: String,
}

fn build_pdf(pages: &[PageSpec]) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! { "F1" => font_id },
    });
    let mut kids: Vec<Object> = Vec::new();
    for spec in pages {
        let content_id = doc.add_object(Stream::new(dictionary! {}, spec.content.clone().into_bytes()));
        let mut page = dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => content_id,
            "Resources" => resources_id,
        };
        if spec.rotate != 0 {
            page.set("Rotate", spec.rotate);
        }
        kids.push(doc.add_object(page).into());
    }
    let count = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn text_op(x: f32, y: f32, text: &str) -> String {
    format!("BT /F1 12 Tf {x} {y} Td ({text}) Tj ET\n")
}

/// Build a PDF from (page, x, y, text) placements; pages 1..=max are created,
/// pages with no placement are empty.
fn pdf_with_text(items: &[(u32, f32, f32, &str)]) -> Vec<u8> {
    let max = items.iter().map(|i| i.0).max().unwrap_or(1);
    let pages: Vec<PageSpec> = (1..=max)
        .map(|p| PageSpec {
            rotate: 0,
            content: items.iter().filter(|i| i.0 == p).map(|i| text_op(i.1, i.2, i.3)).collect(),
        })
        .collect();
    build_pdf(&pages)
}

#[test]
fn simple_anchor_position() {
    // text "/sn1/" at Td 100 700 on page 1
    let m = find_anchor(&extract_glyphs(&pdf_with_text(&[(1, 100.0, 700.0, "Sign: /sn1/")])).unwrap(), "/sn1/", false);
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].page, 1);
    // "Sign: " advance in Helvetica 12pt: (667+222+556+556+278+278)/1000*12 = 30.684pt
    assert!((m[0].x - 130.684).abs() < 1.0, "x = {}", m[0].x);
    // top-left y = 792 - (700 + cap/ascender height); accept the glyph box top within ±2pt of 792-700-8.6
    assert!((m[0].y_top - 83.4).abs() < 2.0, "y_top = {}", m[0].y_top);
    eprintln!("simple_anchor_position: {:?}", m[0]);
}

#[test]
fn multiple_occurrences_and_pages() {
    let pdf = pdf_with_text(&[
        (1, 72.0, 700.0, "First /sn1/ and"),
        (1, 72.0, 400.0, "second /sn1/ here"),
        (2, 72.0, 700.0, "nothing to see"),
        (3, 72.0, 100.0, "/sn1/"),
    ]);
    let m = find_anchor(&extract_glyphs(&pdf).unwrap(), "/sn1/", false);
    let pages: Vec<u32> = m.iter().map(|g| g.page).collect();
    assert_eq!(pages, vec![1, 1, 3]);
    // drawing order on page 1: the y=700 line first (top-left y smaller)
    assert!(m[0].y_top < m[1].y_top);
    // page 3: baseline at 100 → top-left y about 792-100-8.8 = 683.2
    assert!((m[2].y_top - 683.4).abs() < 2.0, "y_top = {}", m[2].y_top);
    assert!((m[2].x - 72.0).abs() < 1.0, "x = {}", m[2].x);
}

#[test]
fn case_insensitive_default() {
    let glyphs = extract_glyphs(&pdf_with_text(&[(1, 100.0, 700.0, "Sign: /SN1/")])).unwrap();
    assert_eq!(find_anchor(&glyphs, "/sn1/", false).len(), 1);
    assert_eq!(find_anchor(&glyphs, "/sn1/", true).len(), 0);
    assert_eq!(find_anchor(&glyphs, "/SN1/", true).len(), 1);
}

#[test]
fn split_across_tj_operators() {
    let pdf = build_pdf(&[PageSpec {
        rotate: 0,
        content: "BT /F1 12 Tf 100 700 Td (/sn) Tj (1/) Tj ET\n".into(),
    }]);
    let m = find_anchor(&extract_glyphs(&pdf).unwrap(), "/sn1/", false);
    assert_eq!(m.len(), 1);
    assert!((m[0].x - 100.0).abs() < 1.0, "x = {}", m[0].x);
}

/// Documented mapping for `/Rotate 90` (page shown turned 90° clockwise),
/// MediaBox 0 0 612 792, displayed page 792 wide x 612 tall, top-left origin:
///
///   displayed_x = pdf_y,  displayed_y_down = pdf_x
///
/// Text drawn left-to-right in PDF space runs top-to-bottom on screen, and
/// the glyph's "up" (PDF +y) points to displayed +x. So the box of "/" drawn
/// at baseline origin (100, 700) has its left edge at about displayed x = 700
/// (minus the descender of "/", 19/1000*12 = 0.23pt) and its top edge at
/// displayed y = 100. Its width on screen is the glyph height (ink, ~9pt) and
/// its height is the advance (278/1000*12 = 3.336pt).
#[test]
fn rotated_page_anchor_position() {
    let pdf = build_pdf(&[PageSpec { rotate: 90, content: text_op(100.0, 700.0, "/sn1/") }]);
    let m = find_anchor(&extract_glyphs(&pdf).unwrap(), "/sn1/", false);
    assert_eq!(m.len(), 1);
    let g = &m[0];
    eprintln!("rotated_page_anchor_position: {g:?}");
    assert_eq!(g.page, 1);
    assert!((g.x - 700.0).abs() < 1.0, "x = {}", g.x);
    assert!((g.y_top - 100.0).abs() < 1.0, "y_top = {}", g.y_top);
    assert!((g.h - 3.336).abs() < 0.5, "h = {}", g.h);
    assert!(g.w > 7.0 && g.w < 11.0, "w = {}", g.w);
    // raw PDF user space (unrotated, y-up) baseline origin is untouched by /Rotate
    assert!((g.raw_x - 100.0).abs() < 0.01, "raw_x = {}", g.raw_x);
    assert!((g.raw_y - 700.0).abs() < 0.01, "raw_y = {}", g.raw_y);
}

/// Same text unrotated: raw values equal the Td operands, y_top is the flip.
#[test]
fn raw_and_top_left_values_agree_unrotated() {
    let m = find_anchor(&extract_glyphs(&pdf_with_text(&[(1, 100.0, 700.0, "/sn1/")])).unwrap(), "/sn1/", true);
    assert_eq!(m.len(), 1);
    assert!((m[0].raw_x - 100.0).abs() < 0.01);
    assert!((m[0].raw_y - 700.0).abs() < 0.01);
    assert!((m[0].x - 100.0).abs() < 0.01);
    // y_top + h spans the baseline flip: 792-700 = 92 lies inside [y_top, y_top+h]
    assert!(m[0].y_top < 92.0 && m[0].y_top + m[0].h >= 92.0);
}

/// Review Focus 1, scaled CTM: text inside a form XObject with /Matrix
/// [2 0 0 2 0 0], invoked under `1 0 0 1 50 50 cm`. Text at Td 10 300 inside
/// the form lands at PDF (50 + 2*10, 50 + 2*300) = (70, 650), drawn at 24pt.
#[test]
fn scaled_form_xobject_anchor_position() {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let form_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), 306.into(), 396.into()],
            "Matrix" => vec![2.into(), 0.into(), 0.into(), 2.into(), 0.into(), 0.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
        },
        text_op(10.0, 300.0, "/sn1/").into_bytes(),
    ));
    let content_id = doc.add_object(Stream::new(dictionary! {}, b"q 1 0 0 1 50 50 cm /X1 Do Q\n".to_vec()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Contents" => content_id,
        "Resources" => dictionary! { "XObject" => dictionary! { "X1" => form_id } },
    });
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 }));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();

    let m = find_anchor(&extract_glyphs(&pdf).unwrap(), "/sn1/", false);
    assert_eq!(m.len(), 1);
    let g = &m[0];
    eprintln!("scaled_form_xobject_anchor_position: {g:?}");
    assert!((g.raw_x - 70.0).abs() < 0.01 && (g.raw_y - 650.0).abs() < 0.01);
    assert!((g.x - 70.0).abs() < 0.01);
    // 24pt "/": ink top 737/1000*24 = 17.688 above the baseline → 792-650-17.688
    assert!((g.y_top - 124.312).abs() < 0.1, "y_top = {}", g.y_top);
    assert!((g.w - 6.672).abs() < 0.1, "w = {}", g.w);
}
