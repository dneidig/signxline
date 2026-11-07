//! `anchors <pdf> <needle>`: print one line per (case-insensitive) match.
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("usage: anchors <pdf> <needle>");
        std::process::exit(2);
    }
    let bytes = std::fs::read(&args[1]).unwrap_or_else(|e| {
        eprintln!("cannot read {}: {e}", args[1]);
        std::process::exit(1);
    });
    let t0 = Instant::now();
    let glyphs = anchors::extract_glyphs(&bytes).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let elapsed = t0.elapsed();
    for g in anchors::find_anchor(&glyphs, &args[2], false) {
        println!(
            "page={} x={:.3} y_top={:.3} w={:.3} h={:.3} raw_x={:.3} raw_y={:.3}",
            g.page, g.x, g.y_top, g.w, g.h, g.raw_x, g.raw_y
        );
    }
    let pages = glyphs.last().map_or(0, |g| g.page);
    let unmapped = glyphs.iter().filter(|g| g.ch == anchors::UNMAPPED.to_string()).count();
    eprintln!(
        "glyphs={} unmapped={} pages_with_text<= {} extract_ms={:.2}",
        glyphs.len(),
        unmapped,
        pages,
        elapsed.as_secs_f64() * 1000.0
    );
}
