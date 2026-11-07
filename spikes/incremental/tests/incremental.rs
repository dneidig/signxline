//! Spike B tests: stamping, flattening and incremental saves with lopdf.
//!
//! Fixtures: `World_Wide_Corp_lorem.pdf` and `World_Wide_Corp_fields.pdf` from
//! the pinned `code-examples-node` checkout (MIT, `spikes/.cache/`, fetched by
//! `spikes/fetch-fixtures.sh`). The pinned `World_Wide_Corp_fields.pdf` has no
//! AcroForm (its "fields" are DocuSign anchor strings such as `/text1/`), so
//! the flatten test adds real AcroForm fields to it with lopdf first.

use incremental::{append_incremental, flatten_acroform, stamp_text};
use lopdf::{Dictionary, Document, Object, Stream, StringFormat, dictionary};

const CACHE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../.cache/code-examples-node/demo_documents");

fn fixture() -> Vec<u8> {
    std::fs::read(format!("{CACHE}/World_Wide_Corp_lorem.pdf")).expect("run spikes/fetch-fixtures.sh first")
}

fn fields_fixture() -> Vec<u8> {
    std::fs::read(format!("{CACHE}/World_Wide_Corp_fields.pdf")).expect("run spikes/fetch-fixtures.sh first")
}

fn add_info_key(d: &mut Document) {
    let info_id = match d.trailer.get(b"Info").and_then(Object::as_reference) {
        Ok(id) => id,
        Err(_) => {
            let id = d.add_object(Dictionary::new());
            d.trailer.set("Info", id);
            id
        }
    };
    let info = d.get_object_mut(info_id).and_then(Object::as_dict_mut).unwrap();
    info.set("SpikeB", Object::String(b"incremental".to_vec(), StringFormat::Literal));
}

fn info_value(d: &Document) -> Option<Vec<u8>> {
    let id = d.trailer.get(b"Info").and_then(Object::as_reference).ok()?;
    let info = d.get_dictionary(id).ok()?;
    info.get(b"SpikeB").and_then(Object::as_str).ok().map(<[u8]>::to_vec)
}

/// A small PDF saved by lopdf with object streams and a cross-reference stream.
fn xref_stream_fixture() -> Vec<u8> {
    let mut doc = Document::load_mem(&fixture()).unwrap();
    let mut out = Vec::new();
    doc.save_modern(&mut out).unwrap();
    assert!(contains(&out, b"/ObjStm"), "fixture should use object streams");
    assert!(contains(&out, b"/XRef"), "fixture should use an xref stream");
    out
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// The bytes after the original: the appended update section.
fn tail<'a>(n: &'a [u8], o: &[u8]) -> &'a [u8] {
    &n[o.len()..]
}

#[test]
fn incremental_keeps_prefix() {
    let o = fixture();
    let n = append_incremental(&o, add_info_key).unwrap();
    assert!(n.len() > o.len());
    assert_eq!(&n[..o.len()], &o[..]);
}

#[test]
fn incremental_output_reparses() {
    let o = fixture();
    let before = Document::load_mem(&o).unwrap().get_pages().len();
    let n = append_incremental(&o, add_info_key).unwrap();
    let d = Document::load_mem(&n).expect("output reparses");
    assert_eq!(d.get_pages().len(), before);
    assert_eq!(info_value(&d).as_deref(), Some(&b"incremental"[..]));
    // read through the new section and its /Prev chain, not by repair
    assert_eq!(d.xref_recovery, None);
    assert_eq!(d.xref_section_count, 2);
    let strict = lopdf::LoadOptions { strict: true, ..Default::default() };
    Document::load_mem_with_options(&n, strict).expect("output loads strictly");
}

#[test]
fn incremental_writes_only_changed_objects_and_prev() {
    let o = fixture();
    let n = append_incremental(&o, add_info_key).unwrap();
    let t = tail(&n, &o);
    // one changed object (Info), a classic xref table (the original has one) and a trailer with /Prev
    let objs = t.windows(4).filter(|w| w == b" obj").count();
    assert_eq!(objs, 1, "only the Info dictionary is rewritten: {}", String::from_utf8_lossy(t));
    assert!(contains(t, b"\nxref\n") || t.starts_with(b"xref\n"));
    assert!(contains(t, b"/Prev "));
    assert!(t.ends_with(b"%%EOF\n") || t.ends_with(b"%%EOF"));
}

#[test]
fn incremental_on_xref_stream_original_writes_xref_stream() {
    let o = xref_stream_fixture();
    let n = append_incremental(&o, add_info_key).unwrap();
    assert_eq!(&n[..o.len()], &o[..]);
    let t = tail(&n, &o);
    assert!(!contains(t, b"\nxref\n") && !t.starts_with(b"xref"), "no classic table after an xref stream");
    assert!(contains(t, b"/XRef"));
    assert!(contains(t, b"/Prev "));
    let d = Document::load_mem(&n).expect("output reparses");
    assert_eq!(d.get_pages().len(), 1);
    assert_eq!(info_value(&d).as_deref(), Some(&b"incremental"[..]));
}

#[test]
fn incremental_chains_twice() {
    let o = fixture();
    let n1 = append_incremental(&o, add_info_key).unwrap();
    let n2 = append_incremental(&n1, |d| {
        d.catalog_mut().unwrap().set("SpikeB2", true);
    })
    .unwrap();
    assert_eq!(&n2[..n1.len()], &n1[..]);
    let d = Document::load_mem(&n2).unwrap();
    assert_eq!(info_value(&d).as_deref(), Some(&b"incremental"[..]));
    assert!(d.catalog().unwrap().get(b"SpikeB2").unwrap().as_bool().unwrap());
}

#[test]
fn stamped_text_is_extractable() {
    let o = fixture();
    let n = stamp_text(&o, 1, 100.0, 200.0, "SIGNED-OK").unwrap();
    let glyphs = anchors::extract_glyphs(&n).unwrap();
    let hits = anchors::find_anchor(&glyphs, "SIGNED-OK", true);
    assert_eq!(hits.len(), 1, "stamped text found once");
    let g = &hits[0];
    assert_eq!(g.page, 1);
    assert!((g.x - 100.0).abs() < 0.5, "x = {}", g.x);
    // y_top is the top of the cap height (Helvetica 718/1000 em); 'S' ink overshoots a little.
    assert!((g.y_top - 200.0).abs() < 1.5, "y_top = {}", g.y_top);
    // the original text survives
    assert!(!anchors::find_anchor(&glyphs, "World Wide Corp", false).is_empty());
}

#[test]
fn stamped_text_on_rotated_page_reads_at_displayed_position() {
    let mut doc = Document::load_mem(&fixture()).unwrap();
    let page = doc.get_pages()[&1];
    doc.get_dictionary_mut(page).unwrap().set("Rotate", 90);
    let mut o = Vec::new();
    doc.save_to(&mut o).unwrap();
    let n = stamp_text(&o, 1, 100.0, 200.0, "SIGNED-OK").unwrap();
    let glyphs = anchors::extract_glyphs(&n).unwrap();
    let hits = anchors::find_anchor(&glyphs, "SIGNED-OK", true);
    assert_eq!(hits.len(), 1);
    assert!((hits[0].x - 100.0).abs() < 0.5, "x = {}", hits[0].x);
    assert!((hits[0].y_top - 200.0).abs() < 1.5, "y_top = {}", hits[0].y_top);
    // the run reads left to right on the displayed page
    let s = anchors::find_anchor(&glyphs, "K", true);
    assert!(s.iter().any(|k| k.x > hits[0].x + 30.0 && (k.y_top - hits[0].y_top).abs() < 1.0));
}

/// Adds two text fields (with values and /AP appearance streams) and one
/// checked checkbox to page 1 of `World_Wide_Corp_fields.pdf`.
fn acroform_fixture() -> Vec<u8> {
    let mut doc = Document::load_mem(&fields_fixture()).unwrap();
    let page_id = doc.get_pages()[&1];
    let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let mut annots = Vec::new();
    let mut fields = Vec::new();
    for (name, value, rect) in [("text1", "ALPHA-VALUE", [200.0, 600.0, 360.0, 620.0]), ("text2", "BRAVO-VALUE", [200.0, 570.0, 360.0, 590.0])] {
        let ap = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 160.into(), 20.into()],
                "Resources" => dictionary! { "Font" => dictionary! { "Helv" => font } },
            },
            format!("/Tx BMC q BT /Helv 10 Tf 2 6 Td ({value}) Tj ET Q EMC").into_bytes(),
        );
        let ap = doc.add_object(ap);
        let w = doc.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx",
            "T" => Object::string_literal(name), "V" => Object::string_literal(value),
            "Rect" => rect.iter().map(|&v| Object::Real(v)).collect::<Vec<_>>(),
            "P" => page_id, "F" => 4,
            "AP" => dictionary! { "N" => ap },
        });
        annots.push(Object::Reference(w));
        fields.push(Object::Reference(w));
    }
    // checkbox: on-state appearance draws an "X" (ZapfDingbats-free, plain Helvetica)
    let on = doc.add_object(Stream::new(
        dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 12.into(), 12.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "Helv" => font } } },
        b"q BT /Helv 10 Tf 2 2 Td (X) Tj ET Q".to_vec(),
    ));
    let off = doc.add_object(Stream::new(
        dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 12.into(), 12.into()] },
        Vec::new(),
    ));
    let cb = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Btn",
        "T" => Object::string_literal("c1"), "V" => "Yes", "AS" => "Yes",
        "Rect" => vec![Object::Real(200.0), Object::Real(540.0), Object::Real(212.0), Object::Real(552.0)],
        "P" => page_id, "F" => 4,
        "AP" => dictionary! { "N" => dictionary! { "Yes" => on, "Off" => off } },
    });
    annots.push(Object::Reference(cb));
    fields.push(Object::Reference(cb));
    doc.get_dictionary_mut(page_id).unwrap().set("Annots", annots);
    let acro = doc.add_object(dictionary! { "Fields" => fields, "DA" => Object::string_literal("/Helv 0 Tf 0 g") });
    doc.catalog_mut().unwrap().set("AcroForm", acro);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn flatten_removes_acroform() {
    let o = acroform_fixture();
    // hayro's interpret_page also draws widget appearance streams, so the value is
    // visible before flattening too. After flattening there are no widgets left
    // (asserted below), so any hit must come from the page content itself.
    let before = anchors::extract_glyphs(&o).unwrap();
    assert_eq!(anchors::find_anchor(&before, "ALPHA-VALUE", true).len(), 1);

    let n = flatten_acroform(&o).unwrap();
    let d = Document::load_mem(&n).unwrap();
    assert!(d.catalog().unwrap().get(b"AcroForm").is_err(), "no /AcroForm in catalog");
    for (_, page_id) in d.get_pages() {
        let page = d.get_dictionary(page_id).unwrap();
        if let Ok(annots) = page.get(b"Annots") {
            let annots = d.dereference(annots).unwrap().1.as_array().unwrap();
            for a in annots {
                let a = d.dereference(a).unwrap().1.as_dict().unwrap();
                assert_ne!(a.get(b"Subtype").unwrap().as_name().unwrap(), b"Widget");
            }
        }
    }
    let glyphs = anchors::extract_glyphs(&n).unwrap();
    for (value, x, y_top) in [("ALPHA-VALUE", 202.0, 792.0 - 606.0 - 7.18), ("BRAVO-VALUE", 202.0, 792.0 - 576.0 - 7.18)] {
        let hits = anchors::find_anchor(&glyphs, value, true);
        assert_eq!(hits.len(), 1, "{value} visible after flattening");
        assert!((hits[0].x - x).abs() < 0.5, "{value} x = {}", hits[0].x);
        assert!((hits[0].y_top - y_top).abs() < 1.5, "{value} y_top = {}", hits[0].y_top);
    }
    let x = anchors::find_anchor(&glyphs, "X", true);
    assert!(x.iter().any(|g| (g.x - 202.0).abs() < 0.5), "checkbox on-state drawn");
    // page text is still there
    assert!(!anchors::find_anchor(&glyphs, "/text1/", true).is_empty());
}
