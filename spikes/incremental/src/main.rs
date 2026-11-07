//! `incremental-cli check <dir>...`: run `append_incremental` (an Info-only
//! edit: add `/SpikeB (incremental)` to the document information dictionary)
//! on every `*.pdf` under the directories and check, per file:
//!
//! - prefix: the original bytes are an exact prefix of the output;
//! - re-parse: lopdf loads the output, from the new `startxref`, without
//!   xref recovery whenever the original needed none (and strictly when the
//!   original loads strictly), with the same page count and the new Info key;
//! - render: hayro opens the output and renders page 1, and the pixmap is
//!   byte-identical to the original's page 1 render.
//!
//! Prints one tab-separated line per file and a summary.
//!
//! `incremental-cli flatten <pdf> <out>`: flatten_acroform a file.

use lopdf::{Dictionary, Document, LoadOptions, Object, StringFormat};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

fn add_info_key(d: &mut Document) {
    let info_id = match d.trailer.get(b"Info").and_then(Object::as_reference) {
        Ok(id) if d.get_dictionary(id).is_ok() => id,
        _ => {
            let id = d.add_object(Dictionary::new());
            d.trailer.set("Info", id);
            id
        }
    };
    let info = d.get_object_mut(info_id).and_then(Object::as_dict_mut).unwrap();
    info.set("SpikeB", Object::String(b"incremental".to_vec(), StringFormat::Literal));
}

fn info_ok(d: &Document) -> bool {
    let Ok(id) = d.trailer.get(b"Info").and_then(Object::as_reference) else { return false };
    d.get_dictionary(id).ok().and_then(|i| i.get(b"SpikeB").ok()).and_then(|v| v.as_str().ok()) == Some(&b"incremental"[..])
}

fn strict() -> LoadOptions {
    LoadOptions { strict: true, ..Default::default() }
}

/// hayro: (page count, page-1 RGBA pixels) or an error.
fn render(bytes: &[u8]) -> Result<(usize, Vec<u8>), String> {
    let r = catch_unwind(AssertUnwindSafe(|| {
        let pdf = hayro::hayro_syntax::Pdf::new(bytes.to_vec()).map_err(|e| format!("hayro load: {e:?}"))?;
        let pages = pdf.pages();
        let n = pages.len();
        let page = pages.first().ok_or("hayro: no pages")?;
        let cache = hayro::RenderCache::new();
        let pix = hayro::render(
            page,
            &cache,
            &hayro::hayro_interpret::InterpreterSettings::default(),
            &hayro::RenderSettings::default(),
            &hayro::PixmapSettings { x_scale: 0.5, y_scale: 0.5, ..Default::default() },
        );
        Ok((n, pix.data_as_u8_slice().to_vec()))
    }));
    r.unwrap_or_else(|p| Err(format!("hayro panic: {}", panic_msg(&p))))
}

fn panic_msg(p: &Box<dyn std::any::Any + Send>) -> String {
    p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
            out.push(p);
        }
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Returns (status, details). Status is one of OK, RENDER_DIFF (output fine,
/// pixels differ), PREFIX_FAIL, REPARSE_FAIL, RENDER_FAIL, REFUSED,
/// BASELINE_LOAD_FAIL (lopdf cannot load the original), BASELINE_RENDER_FAIL
/// (hayro cannot open/render the original; the output is still prefix- and
/// lopdf-checked).
fn check(path: &Path) -> (String, String) {
    let o = std::fs::read(path).unwrap();
    let kind = match incremental::last_xref_section(&o) {
        Ok((_, k)) => format!("{k:?}"),
        Err(_) => "None".into(),
    };
    let objstm = contains(&o, b"/ObjStm");
    let hybrid = contains(&o, b"/XRefStm");
    let feat = format!("last={kind} objstm={objstm} hybrid={hybrid} enc={}", contains(&o, b"/Encrypt"));

    let od = match catch_unwind(|| Document::load_mem(&o)) {
        Ok(Ok(d)) => d,
        Ok(Err(e)) => return ("BASELINE_LOAD_FAIL".into(), format!("{feat} lopdf: {e}")),
        Err(p) => return ("BASELINE_LOAD_FAIL".into(), format!("{feat} lopdf panic: {}", panic_msg(&p))),
    };
    let o_strict = matches!(catch_unwind(|| Document::load_mem_with_options(&o, strict())), Ok(Ok(_)));
    let o_render = render(&o);
    let feat = format!("{feat} rev={} recovery={:?} strict={o_strict}", od.xref_section_count, od.xref_recovery);

    let n = match catch_unwind(|| incremental::append_incremental(&o, add_info_key)) {
        Ok(Ok(n)) => n,
        Ok(Err(e)) => return ("REFUSED".into(), format!("{feat} {e}")),
        Err(p) => return ("REFUSED".into(), format!("{feat} panic: {}", panic_msg(&p))),
    };
    if n.len() < o.len() || n[..o.len()] != o[..] {
        return ("PREFIX_FAIL".into(), feat);
    }
    let (new_start, _) = incremental::last_xref_section(&n).unwrap();
    let nd = match catch_unwind(|| Document::load_mem(&n)) {
        Ok(Ok(d)) => d,
        Ok(Err(e)) => return ("REPARSE_FAIL".into(), format!("{feat} lopdf: {e}")),
        Err(p) => return ("REPARSE_FAIL".into(), format!("{feat} lopdf panic: {}", panic_msg(&p))),
    };
    let mut problems = Vec::new();
    if nd.xref_recovery.is_some() && od.xref_recovery.is_none() {
        problems.push(format!("output needed xref recovery {:?}", nd.xref_recovery));
    }
    if nd.xref_recovery.is_none() && nd.xref_start != new_start {
        problems.push(format!("lopdf xref_start {} != new section {new_start}", nd.xref_start));
    }
    if o_strict && !matches!(catch_unwind(|| Document::load_mem_with_options(&n, strict())), Ok(Ok(_))) {
        problems.push("strict load fails on output but not on original".into());
    }
    if nd.get_pages().len() != od.get_pages().len() {
        problems.push(format!("pages {} -> {}", od.get_pages().len(), nd.get_pages().len()));
    }
    if !info_ok(&nd) {
        problems.push("new /Info key not visible".into());
    }
    if !problems.is_empty() {
        return ("REPARSE_FAIL".into(), format!("{feat} {}", problems.join("; ")));
    }
    match (o_render, render(&n)) {
        (Err(e), _) => ("BASELINE_RENDER_FAIL".into(), format!("{feat} {e}")),
        (Ok(_), Err(e)) => ("RENDER_FAIL".into(), format!("{feat} {e}")),
        (Ok((op, opix)), Ok((np, npix))) => {
            if op != np {
                ("RENDER_FAIL".into(), format!("{feat} hayro pages {op} -> {np}"))
            } else if opix != npix {
                ("RENDER_DIFF".into(), feat)
            } else {
                ("OK".into(), feat)
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("check") if args.len() > 2 => {
            std::panic::set_hook(Box::new(|_| {}));
            let mut files = Vec::new();
            for d in &args[2..] {
                walk(Path::new(d), &mut files);
            }
            let mut counts = std::collections::BTreeMap::<String, usize>::new();
            for f in &files {
                let (status, detail) = check(f);
                println!("{status}\t{}\t{detail}", f.display());
                *counts.entry(status).or_default() += 1;
            }
            println!("# files={} {counts:?}", files.len());
        }
        Some("flatten") if args.len() == 4 => {
            let o = std::fs::read(&args[2]).unwrap();
            let n = incremental::flatten_acroform(&o).unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1)
            });
            std::fs::write(&args[3], n).unwrap();
        }
        Some("compare") if args.len() == 4 => {
            // page-1 render difference (pixels whose RGBA differs by > 16 in any channel)
            let (pa, a) = render(&std::fs::read(&args[2]).unwrap()).unwrap();
            let (pb, b) = render(&std::fs::read(&args[3]).unwrap()).unwrap();
            let diff = a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| p.abs_diff(*q) > 16)).count();
            println!("pages {pa} vs {pb}; page-1 pixels {} vs {}; differing {diff}", a.len() / 4, b.len() / 4);
        }
        Some("modern") if args.len() == 4 => {
            // re-save with object streams + an xref stream (corpus generator)
            let mut d = Document::load_mem(&std::fs::read(&args[2]).unwrap()).unwrap();
            let mut v = Vec::new();
            d.save_modern(&mut v).unwrap();
            std::fs::write(&args[3], v).unwrap();
        }
        _ => {
            eprintln!("usage: incremental-cli check <dir>... | incremental-cli flatten <in.pdf> <out.pdf>");
            std::process::exit(2);
        }
    }
}
