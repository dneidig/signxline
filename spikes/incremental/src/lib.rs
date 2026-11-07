//! Spike B (throwaway): stamping, flattening and incremental saves with lopdf.
//!
//! - `stamp_text` and `flatten_acroform` edit the document in memory and save
//!   it with a full rewrite (`Document::save_to`).
//! - `append_incremental` loads the original, lets the caller edit the loaded
//!   `Document`, diffs the object table against a snapshot taken before the
//!   edit, and appends only the changed or new objects, followed by a new
//!   cross-reference section (classic table or xref stream, matching the
//!   original's last section) and a trailer with `/Prev`. The original bytes
//!   are copied unchanged, so they are an exact prefix of the output.
//!
//! lopdf 0.47 ships `IncrementalDocument`, which can do the writing, but its
//! edit model (clone objects into a separate `new_document`) does not fit the
//! brief's `FnOnce(&mut Document)` signature, and it takes `/Prev` and the
//! section type from lopdf's parsed state rather than from the file's final
//! `startxref`. The section writer here is ~100 lines and uses only
//! `lopdf::Writer::write_object` for object serialisation.

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, Writer, dictionary};
use std::collections::BTreeMap;
use std::io::Write;

// ---------------------------------------------------------------------------
// shared helpers

fn load(pdf: &[u8]) -> Result<Document, String> {
    Document::load_mem(pdf).map_err(|e| format!("lopdf cannot load PDF: {e}"))
}

fn save(doc: &mut Document) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| format!("lopdf cannot save PDF: {e}"))?;
    Ok(out)
}

fn num(o: &Object) -> Option<f64> {
    match o {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(r) => Some(*r as f64),
        _ => None,
    }
}

fn rect(doc: &Document, o: &Object) -> Option<[f64; 4]> {
    let arr = doc.dereference(o).ok()?.1.as_array().ok()?;
    if arr.len() != 4 {
        return None;
    }
    let v: Vec<f64> = arr.iter().map(|x| doc.dereference(x).ok().and_then(|(_, x)| num(x))).collect::<Option<_>>()?;
    Some([v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])])
}

/// A page attribute, following `/Parent` for inheritable keys.
fn inherited<'a>(doc: &'a Document, page_id: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut node = doc.get_dictionary(page_id).ok()?;
    for _ in 0..64 {
        if let Ok(v) = node.get(key) {
            return Some(v);
        }
        let parent = node.get(b"Parent").and_then(Object::as_reference).ok()?;
        node = doc.get_dictionary(parent).ok()?;
    }
    None
}

/// Make the page's `/Resources` a direct dictionary owned by the page (copying
/// an inherited or shared one) so that adding entries changes nothing else.
fn own_resources(doc: &mut Document, page_id: ObjectId) -> Result<(), String> {
    let res = inherited(doc, page_id, b"Resources").cloned();
    let mut dict = match res {
        Some(o) => doc.dereference(&o).map_err(|e| e.to_string())?.1.as_dict().cloned().unwrap_or_default(),
        None => Dictionary::new(),
    };
    // also own the sub-dictionaries we add to
    for key in [&b"Font"[..], b"XObject"] {
        if let Ok(o) = dict.get(key).cloned() {
            let sub = doc.dereference(&o).ok().and_then(|(_, s)| s.as_dict().ok().cloned()).unwrap_or_default();
            dict.set(key, sub);
        }
    }
    doc.get_dictionary_mut(page_id).map_err(|e| e.to_string())?.set("Resources", dict);
    Ok(())
}

/// Add `value` under a fresh name in the page's `/Resources /<category>`, returning the name.
fn add_resource(doc: &mut Document, page_id: ObjectId, category: &[u8], prefix: &str, value: Object) -> Result<String, String> {
    let page = doc.get_dictionary_mut(page_id).map_err(|e| e.to_string())?;
    let res = page.get_mut(b"Resources").and_then(Object::as_dict_mut).map_err(|e| e.to_string())?;
    if !res.has(category) {
        res.set(category, Dictionary::new());
    }
    let sub = res.get_mut(category).and_then(Object::as_dict_mut).map_err(|e| e.to_string())?;
    let name = (1..).map(|i| format!("{prefix}{i}")).find(|n| !sub.has(n.as_bytes())).unwrap();
    sub.set(name.as_bytes(), value);
    Ok(name)
}

/// Wrap the page's existing content in `q ... Q` and append `extra` after it,
/// so a CTM left changed by the original content cannot move the addition.
fn append_content(doc: &mut Document, page_id: ObjectId, extra: &[u8]) -> Result<(), String> {
    let existing: Vec<Object> = match doc.get_dictionary(page_id).map_err(|e| e.to_string())?.get(b"Contents") {
        Ok(Object::Reference(r)) => match doc.get_object(*r) {
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![Object::Reference(*r)],
        },
        Ok(Object::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let open = doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let mut body = b"\nQ\n".to_vec();
    body.extend_from_slice(extra);
    let close = doc.add_object(Stream::new(Dictionary::new(), body));
    let mut contents = vec![Object::Reference(open)];
    contents.extend(existing);
    contents.push(Object::Reference(close));
    doc.get_dictionary_mut(page_id).map_err(|e| e.to_string())?.set("Contents", contents);
    Ok(())
}

fn page_id(doc: &Document, page: u32) -> Result<ObjectId, String> {
    doc.get_pages().get(&page).copied().ok_or_else(|| format!("no page {page}"))
}

fn serialise(o: &Object) -> Vec<u8> {
    let mut v = Vec::new();
    Writer::write_object(&mut v, o).expect("write to Vec");
    v
}

// ---------------------------------------------------------------------------
// stamp_text

/// Font size used by `stamp_text`.
pub const STAMP_SIZE: f64 = 12.0;
/// Helvetica cap height (AFM `CapHeight 718`): `y_top` is the top of the capitals.
const HELVETICA_CAP: f64 = 0.718;

/// Draw `text` in Helvetica 12 on `page` (1-based). `(x, y_top)` is the top-left
/// of the text (left edge, top of the capitals) in top-left displayed-page
/// points, the same frame as `anchors::GlyphBox` (crop box origin, `/Rotate`
/// applied, y down). On a rotated page the text is drawn upright as displayed.
/// Text is written as a literal string in WinAnsiEncoding; only ASCII is
/// supported in the spike.
pub fn stamp_text(pdf: &[u8], page: u32, x: f32, y_top: f32, text: &str) -> Result<Vec<u8>, String> {
    if !text.is_ascii() {
        return Err("spike stamp_text supports ASCII only".into());
    }
    let mut doc = load(pdf)?;
    if doc.is_encrypted() || doc.was_encrypted() {
        return Err("encrypted PDFs are not supported".into());
    }
    let pid = page_id(&doc, page)?;
    let crop = inherited(&doc, pid, b"CropBox")
        .and_then(|o| rect(&doc, o))
        .or_else(|| inherited(&doc, pid, b"MediaBox").and_then(|o| rect(&doc, o)))
        .unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let rotate = inherited(&doc, pid, b"Rotate").and_then(num).unwrap_or(0.0) as i64;
    let rotate = rotate.rem_euclid(360);
    let [cx0, cy0, cx1, cy1] = crop;
    // displayed point (X, Y) of the baseline start -> raw user space; text
    // matrix columns = displayed "right" and "up" directions in raw space.
    let (dx, dy) = (x as f64, y_top as f64 + HELVETICA_CAP * STAMP_SIZE);
    let (rx, ry, m) = match rotate {
        0 => (cx0 + dx, cy1 - dy, [1, 0, 0, 1]),
        90 => (cx0 + dy, cy0 + dx, [0, 1, -1, 0]),
        180 => (cx1 - dx, cy0 + dy, [-1, 0, 0, -1]),
        270 => (cx1 - dy, cy1 - dx, [0, -1, 1, 0]),
        r => return Err(format!("unsupported /Rotate {r}")),
    };
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding",
    });
    own_resources(&mut doc, pid)?;
    let name = add_resource(&mut doc, pid, b"Font", "SxF", Object::Reference(font))?;
    let s = serialise(&Object::string_literal(text));
    let mut content = format!(
        "BT /{name} {STAMP_SIZE} Tf 0 g {} {} {} {} {rx:.3} {ry:.3} Tm ",
        m[0], m[1], m[2], m[3]
    )
    .into_bytes();
    content.extend_from_slice(&s);
    content.extend_from_slice(b" Tj ET\n");
    append_content(&mut doc, pid, &content)?;
    save(&mut doc)
}

// ---------------------------------------------------------------------------
// flatten_acroform

/// The normal appearance stream id of a widget, honouring `/AS` for
/// appearance-state dictionaries (checkboxes, radio buttons).
fn normal_appearance(doc: &Document, widget: &Dictionary) -> Option<ObjectId> {
    let ap = doc.dereference(widget.get(b"AP").ok()?).ok()?.1.as_dict().ok()?;
    match ap.get(b"N").ok()? {
        Object::Reference(r) => match doc.get_object(*r).ok()? {
            Object::Stream(_) => Some(*r),
            Object::Dictionary(states) => states.get(widget.get(b"AS").ok()?.as_name().ok()?).ok()?.as_reference().ok(),
            _ => None,
        },
        Object::Dictionary(states) => states.get(widget.get(b"AS").ok()?.as_name().ok()?).ok()?.as_reference().ok(),
        _ => None,
    }
}

fn matrix_of(doc: &Document, d: &Dictionary) -> [f64; 6] {
    let m = d.get(b"Matrix").ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok());
    match m {
        Some(a) if a.len() == 6 => {
            let v: Option<Vec<f64>> = a.iter().map(num).collect();
            v.map(|v| [v[0], v[1], v[2], v[3], v[4], v[5]]).unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
        }
        _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    }
}

/// Draw each visible widget's normal appearance stream into its page (ISO
/// 32000-1 12.5.5: map the appearance BBox, transformed by its Matrix, onto
/// the annotation Rect), then remove the widget annotations and `/AcroForm`.
/// Widgets without an appearance stream (e.g. `/NeedAppearances true` forms)
/// are removed without drawing anything; the spike does not synthesise
/// appearances. Saved with a full rewrite; unreachable objects are pruned.
pub fn flatten_acroform(pdf: &[u8]) -> Result<Vec<u8>, String> {
    let mut doc = load(pdf)?;
    if doc.is_encrypted() || doc.was_encrypted() {
        return Err("encrypted PDFs are not supported".into());
    }
    for (_, pid) in doc.get_pages() {
        let annots: Vec<Object> = match doc.get_dictionary(pid).map_err(|e| e.to_string())?.get(b"Annots") {
            Ok(o) => match doc.dereference(o) {
                Ok((_, Object::Array(a))) => a.clone(),
                _ => continue,
            },
            Err(_) => continue,
        };
        let mut keep = Vec::new();
        let mut draws = Vec::new();
        for a in annots {
            let Ok((_, Object::Dictionary(d))) = doc.dereference(&a) else {
                keep.push(a);
                continue;
            };
            if d.get(b"Subtype").and_then(Object::as_name).ok() != Some(&b"Widget"[..]) {
                keep.push(a);
                continue;
            }
            let flags = d.get(b"F").ok().and_then(num).unwrap_or(0.0) as i64;
            let hidden = flags & 0b10 != 0 || flags & 0b10_0000 != 0; // Hidden, NoView
            let (Some(ap), Some(r)) = (normal_appearance(&doc, d), d.get(b"Rect").ok().and_then(|o| rect(&doc, o))) else {
                continue;
            };
            if hidden {
                continue;
            }
            let sd = &doc.get_object(ap).and_then(Object::as_stream).map_err(|e| e.to_string())?.dict;
            let Some(bbox) = sd.get(b"BBox").ok().and_then(|o| rect(&doc, o)) else { continue };
            let m = matrix_of(&doc, sd);
            // transformed bbox (axis aligned)
            let pts = [(bbox[0], bbox[1]), (bbox[2], bbox[1]), (bbox[0], bbox[3]), (bbox[2], bbox[3])]
                .map(|(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]));
            let tx0 = pts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
            let ty0 = pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
            let tx1 = pts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
            let ty1 = pts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
            if tx1 - tx0 <= 0.0 || ty1 - ty0 <= 0.0 {
                continue;
            }
            let sx = (r[2] - r[0]) / (tx1 - tx0);
            let sy = (r[3] - r[1]) / (ty1 - ty0);
            draws.push((ap, [sx, 0.0, 0.0, sy, r[0] - sx * tx0, r[1] - sy * ty0]));
        }
        if !draws.is_empty() {
            own_resources(&mut doc, pid)?;
            let mut content = Vec::new();
            for (ap, a) in draws {
                // the appearance stream is already a form XObject; make sure it says so
                if let Ok(Object::Stream(s)) = doc.get_object_mut(ap) {
                    s.dict.set("Type", "XObject");
                    s.dict.set("Subtype", "Form");
                }
                let name = add_resource(&mut doc, pid, b"XObject", "SxFlat", Object::Reference(ap))?;
                writeln!(content, "q {} {} {} {} {} {} cm /{name} Do Q", a[0], a[1], a[2], a[3], a[4], a[5]).unwrap();
            }
            append_content(&mut doc, pid, &content)?;
        }
        let page = doc.get_dictionary_mut(pid).map_err(|e| e.to_string())?;
        if keep.is_empty() {
            page.remove(b"Annots");
        } else {
            page.set("Annots", keep);
        }
    }
    doc.catalog_mut().map_err(|e| e.to_string())?.remove(b"AcroForm");
    doc.prune_objects();
    save(&mut doc)
}

// ---------------------------------------------------------------------------
// append_incremental

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionKind {
    Table,
    Stream,
}

/// The offset after the file's last `startxref` keyword and the kind of
/// cross-reference section found there.
pub fn last_xref_section(pdf: &[u8]) -> Result<(usize, SectionKind), String> {
    let kw = b"startxref";
    let pos = pdf.windows(kw.len()).rposition(|w| w == kw).ok_or("no startxref")?;
    let digits: String = pdf[pos + kw.len()..]
        .iter()
        .skip_while(|b| b.is_ascii_whitespace())
        .take_while(|b| b.is_ascii_digit())
        .map(|&b| b as char)
        .collect();
    let off: usize = digits.parse().map_err(|_| "startxref has no offset")?;
    let at = pdf.get(off..).ok_or("startxref offset beyond end of file")?;
    let at: &[u8] = &at[at.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(0)..];
    if at.starts_with(b"xref") {
        Ok((off, SectionKind::Table))
    } else if at.first().is_some_and(u8::is_ascii_digit) {
        Ok((off, SectionKind::Stream))
    } else {
        Err(format!("startxref {off} points at neither `xref` nor an object"))
    }
}

/// Objects whose bytes describe the file layout; never carried into an update.
fn is_layout_object(o: &Object) -> bool {
    matches!(o.type_name(), Ok(n) if n == b"ObjStm" || n == b"XRef")
}

/// Trailer keys that belong to the old section and must not be copied.
const SECTION_KEYS: &[&[u8]] =
    &[b"Prev", b"XRefStm", b"Size", b"Type", b"W", b"Index", b"Length", b"Filter", b"DecodeParms", b"F", b"FFilter", b"FDecodeParms", b"DL"];

/// Contiguous runs of ids: (first id, entries).
fn runs<T: Copy>(entries: &BTreeMap<u32, T>) -> Vec<(u32, Vec<T>)> {
    let mut out: Vec<(u32, Vec<T>)> = Vec::new();
    for (&id, &e) in entries {
        match out.last_mut() {
            Some((first, v)) if *first + v.len() as u32 == id => v.push(e),
            _ => out.push((id, vec![e])),
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Entry {
    InUse { offset: usize, generation: u16 },
    Free { generation: u16 },
}

/// Load `original`, apply `edit` to the parsed document, and append an
/// incremental update holding only the changed, new or deleted objects.
pub fn append_incremental(original: &[u8], edit: impl FnOnce(&mut Document)) -> Result<Vec<u8>, String> {
    let (prev, kind) = last_xref_section(original)?;
    let mut doc = load(original)?;
    if doc.is_encrypted() || doc.was_encrypted() || doc.trailer.has(b"Encrypt") {
        return Err("encrypted PDFs are not supported by the spike (appended objects would be plaintext)".into());
    }
    let before = doc.objects.clone();
    let prev_size = doc.trailer.get(b"Size").ok().and_then(num).unwrap_or(0.0) as u32;
    edit(&mut doc);

    let mut out = original.to_vec();
    if !matches!(out.last(), Some(b'\n' | b'\r')) {
        out.push(b'\n');
    }
    let mut entries: BTreeMap<u32, Entry> = BTreeMap::new();
    for (&(id, generation), obj) in &doc.objects {
        if is_layout_object(obj) || before.get(&(id, generation)) == Some(obj) {
            continue;
        }
        let mut obj = obj.clone();
        if let Object::Stream(s) = &mut obj {
            let len = s.content.len() as i64;
            s.dict.set("Length", len);
        }
        entries.insert(id, Entry::InUse { offset: out.len(), generation });
        writeln!(out, "{id} {generation} obj").unwrap();
        Writer::write_object(&mut out, &obj).map_err(|e| e.to_string())?;
        out.extend_from_slice(b"\nendobj\n");
    }
    for (&(id, generation), obj) in &before {
        if !is_layout_object(obj) && !doc.objects.contains_key(&(id, generation)) && !entries.contains_key(&id) {
            entries.insert(id, Entry::Free { generation: generation.saturating_add(1) });
        }
    }
    let max_id = entries.keys().next_back().copied().unwrap_or(0).max(doc.max_id);
    let mut size = prev_size.max(max_id + 1);

    let mut trailer = Dictionary::new();
    for (k, v) in doc.trailer.iter() {
        if !SECTION_KEYS.contains(&k.as_slice()) {
            trailer.set(k.clone(), v.clone());
        }
    }
    trailer.set("Prev", prev as i64);

    let start = out.len();
    match kind {
        SectionKind::Table => {
            trailer.set("Size", size as i64);
            out.extend_from_slice(b"xref\n");
            for (first, run) in runs(&entries) {
                writeln!(out, "{first} {}", run.len()).unwrap();
                for e in run {
                    match e {
                        Entry::InUse { offset, generation } => write!(out, "{offset:010} {generation:05} n\r\n"),
                        Entry::Free { generation } => write!(out, "{:010} {generation:05} f\r\n", 0),
                    }
                    .unwrap();
                }
            }
            out.extend_from_slice(b"trailer\n");
            Writer::write_object(&mut out, &Object::Dictionary(trailer)).map_err(|e| e.to_string())?;
        }
        SectionKind::Stream => {
            // the xref stream is itself a new object and lists itself
            let xid = size;
            size += 1;
            entries.insert(xid, Entry::InUse { offset: start, generation: 0 });
            let ow = (1..=8).find(|&w| (start as u64) < 1u64 << (8 * w)).unwrap();
            let mut data = Vec::new();
            let mut index = Vec::new();
            for (first, run) in runs(&entries) {
                index.push(Object::Integer(first as i64));
                index.push(Object::Integer(run.len() as i64));
                for e in run {
                    let (t, f2, f3) = match e {
                        Entry::InUse { offset, generation } => (1u8, offset as u64, generation),
                        Entry::Free { generation } => (0u8, 0, generation),
                    };
                    data.push(t);
                    data.extend_from_slice(&f2.to_be_bytes()[8 - ow..]);
                    data.extend_from_slice(&f3.to_be_bytes());
                }
            }
            trailer.set("Type", "XRef");
            trailer.set("Size", size as i64);
            trailer.set("W", vec![Object::Integer(1), Object::Integer(ow as i64), Object::Integer(2)]);
            trailer.set("Index", index);
            trailer.set("Length", data.len() as i64);
            writeln!(out, "{xid} 0 obj").unwrap();
            Writer::write_object(&mut out, &Object::Stream(Stream::new(trailer, data).with_compression(false)))
                .map_err(|e| e.to_string())?;
            out.extend_from_slice(b"\nendobj\n");
        }
    }
    write!(out, "\nstartxref\n{start}\n%%EOF\n").unwrap();
    Ok(out)
}
