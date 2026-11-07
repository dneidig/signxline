# Spike A: anchor text positions with hayro

- Date: 2026-11-06
- Plan: 1.0 (spikes), Task 2
- Code: `spikes/anchors` (throwaway)
- Toolchain: rustc 1.98.0; `hayro-interpret` 0.9.0, `hayro-syntax` 0.9.0
  (crates.io, default features `embed-fonts` + `embed-cmaps`); `lopdf` 0.47.0
  (dev-dependency, fixtures only)

## Verdict: PASS

All tests pass (5 from the brief, plus 2 added: raw/top-left agreement and a
scaled form XObject), and the real fixture `World_Wide_Corp_lorem.pdf` gives
one `/sn1/` match. So does `World_Wide_Corp_fields.pdf`.

## Question

Can hayro tell us where each glyph sits precisely enough for DocuSign-style
anchor tabs? That means finding `/sn1/` in a PDF and returning its page and a
top-left-origin position in points.

## Approach

- `extract_glyphs` loads the PDF with `hayro_syntax::Pdf`. For each page it
  builds a `hayro_interpret::Context` whose initial transform is
  `page.initial_transform(true)`. That transform removes the crop box offset,
  applies `/Rotate` and flips y. The page is then run through `interpret_page`
  with a custom `Device`. Every method except `draw_glyph_run` is a no-op.
- For each `PositionedGlyph`, the full transform is
  `props.transform * glyph.transform()`. `props.transform` is the CTM, which
  includes the page's initial transform and any `cm` or form `/Matrix`.
  `glyph.transform()` is the text matrix × font size × 1/1000 × the
  standard-font width stretch, which maps glyph space (1000 units/em) to user
  space.
- Text comes from `Glyph::as_unicode()`. A glyph with no mapping gets U+FFFD,
  so string offsets stay aligned.
- `find_anchor` concatenates glyph text per page in drawing order, applies
  `to_lowercase()` to both sides when the search is case-insensitive, runs a
  non-overlapping substring search, and returns the first glyph's box for each
  match.

### Glyph box definition (controller ruling applied)

The ruling defines "glyph box top" as the font's ascent above the baseline.
**hayro 0.9 does not expose font metrics.** The public glyph API has no
ascender, descender, FontBBox or FontDescriptor access. `OutlineGlyph` exposes
`outline()` (a `BezPath` at 1000 upem), `advance_width()`, `as_unicode()`,
`char_code()`, `glyph_id()` and `font_data()`. `font_data()` returns raw
TrueType/CFF bytes for embedded TrueType and CID fonts, and `None` for Type1
fonts and the standard 14. `Type3Glyph` exposes only `advance_width()`.

As the ruling allows, the box is computed **from the glyph outline bounds and
the transform**, in glyph space:

- horizontal extent: from the glyph origin to `advance_width()`
- vertical extent: from `min(0, outline.y0)` to `max(0, outline.y1)`. These are
  the glyph's ink bounds, always widened to include the baseline.

The rectangle is mapped through the full transform, and its axis-aligned
bounding box in the displayed frame gives `x, y_top, w, h`. So `y_top` is the
**ink top of the first glyph of the match**, not the font ascender.

For the brief's fixture, the first glyph is `/` in Helvetica. Its glyph bbox is
`0 -19 278 737`, so the ink top is 737/1000 × 12 = 8.844pt and
`y_top = 792 − 700 − 8.844 = 83.156`. Helvetica's ascender (718) would give
83.384, the brief's 83.4. Both fall inside the brief's ±2pt tolerance; the two
definitions differ by 0.228pt here. The tolerance was not changed.

Consequence: with this definition, `y_top` depends on which glyph starts the
anchor (an `a` has a lower ink top than a `/`). For production anchor
placement, a font-wide ascent read from the PDF FontDescriptor (`/Ascent`) or
from the font program would be more stable. hayro does not provide either.
Production code would have to read the font dictionary itself, through
`hayro_syntax`, by the resource name.

### Coordinate frames

`GlyphBox` carries two spike-local fields besides the ones in the brief:
`raw_x`, `raw_y`. Together they give both values the global constraints ask
for:

| field | frame |
|---|---|
| `x`, `y_top`, `w`, `h` | top-left origin, y down, in the **displayed** page (crop box offset removed, `/Rotate` applied), in points (= DocuSign 72-DPI px) |
| `raw_x`, `raw_y` | the glyph's baseline origin in **raw PDF user space** (unrotated, y up) |

Mapping for `/Rotate 90` (MediaBox `0 0 612 792`, displayed page 792 × 612):
`displayed_x = pdf_y`, `displayed_y_down = pdf_x`. The glyph's up direction
(PDF +y) points to displayed +x, and its advance runs down the screen.
`rotated_page_anchor_position` asserts this mapping. `/sn1/` at Td 100 700
gives `x=699.772` (700 minus the 0.228pt descender of `/`), `y_top=100.0`,
`w=9.072` (ink height), `h=3.336` (advance), and `raw_x=100, raw_y=700`
(unchanged by `/Rotate`).

Review Focus 1 says the position must "come out in unrotated page space".
The brief's test says "reported in the rotated (displayed) page frame". The
spike reports both: the displayed frame in `x/y_top` and unrotated user space in
`raw_x/raw_y`. Plan 1.4 needs to confirm which frame DocuSign anchor positions
use for rotated pages (decided in D-0002 (Proposed)). That cannot be settled from the pinned examples, which
have no rotated pages.

## Test results

`cargo test -p anchors`: 7 passed, 0 failed.

| test | what it checks | measured |
|---|---|---|
| `simple_anchor_position` | page, x ±1pt of 130.684, y_top ±2pt of 83.4 | x=130.684 y_top=83.156 w=3.336 h=9.072 |
| `multiple_occurrences_and_pages` | 3 matches on pages [1,1,3], in drawing order | pass |
| `case_insensitive_default` | `/SN1/` matches `/sn1/` when case-insensitive, not when case-sensitive | pass |
| `split_across_tj_operators` | `(/sn) Tj (1/) Tj` gives 1 match at x=100 | pass |
| `rotated_page_anchor_position` | `/Rotate 90` mapping above | x=699.772 y_top=100.0 w=9.072 h=3.336 raw=(100,700) |
| `raw_and_top_left_values_agree_unrotated` (added) | raw values equal the Td operands; the box straddles the flipped baseline | pass |
| `scaled_form_xobject_anchor_position` (added, Review Focus 1: scaled CTM) | form `/Matrix [2 0 0 2 0 0]` under `1 0 0 1 50 50 cm` | x=70.0 y_top=124.312 w=6.672 h=18.144 raw=(70,650) |

## Real fixtures

Pinned `code-examples-node` @ `079c5eb2`, file `demo_documents/`:

```
$ cargo run -p anchors -- .cache/code-examples-node/demo_documents/World_Wide_Corp_lorem.pdf /sn1/
page=1 x=186.734 y_top=183.573 w=5.986 h=12.167 raw_x=186.734 raw_y=598.320
glyphs=1487 unmapped=0 pages_with_text<= 1 extract_ms=2.13

$ cargo run -p anchors -- .cache/code-examples-node/demo_documents/World_Wide_Corp_fields.pdf /sn1/
page=1 x=186.720 y_top=183.928 w=5.373 h=11.901 raw_x=186.720 raw_y=598.080
glyphs=1119 unmapped=0 pages_with_text<= 1 extract_ms=3.25
```

(The CLI prints the brief's fields, then `raw_x raw_y`. The stderr line holds
diagnostics.)

Cross-check against the content stream of `World_Wide_Corp_lorem.pdf`. The
line is drawn as `q 0.24 0 0 0.24 72 598.32 cm BT 58 0 0 58 0 0 Tm /TT5 1 Tf
[ ... ] TJ`, which is Calibri-Bold at an effective 13.92pt under a scaled CTM.
The reported `raw_y=598.320` equals the `cm` baseline exactly, and the
extracted line text is `Agreed\tand\tsigned:\t/sn1/\t`. `y_top` is 10.1pt above
the baseline (792 − 598.32 − 183.573 = 10.107), which is plausible for `/` at 13.92pt.
This is a real-world case of text under a scaled CTM, and it comes out right.

Other pinned PDFs (same tool, needle `/sn1/`): `Term_Of_Service.pdf` (3
pages) gives a match on page 3 (`x=72.024 y_top=134.094`). The C# copy of
`Terms_of_service.pdf` gives a match on page 1. `World_Wide_Corp_Web_Form.pdf`
gives `x=111.310 y_top=387.460`. Of the 21 PDFs in the pinned repositories, 16 give a match and 5 give
0 matches. The 5 are node's `test/docs/Term_Of_Service.pdf`, and python's
`Term_Of_Service.pdf`, `World_Wide_Corp_Web_Form.pdf` and two
`World_Wide_Corp_fields.pdf` copies. These are different revisions: their bytes
and glyph counts differ from the node demo copies. For the python
`World_Wide_Corp_fields.pdf`, the extracted text has `signed` on the same
baseline (598.08) but no `/sn1/`, so 0 matches is correct there, not a miss.
The other zero-match files were not checked further. None of the fixtures uses object
streams, xref streams or `/Rotate`.

## Fonts without ToUnicode

- From the hayro source (`Glyph::as_unicode` docs) and as observed: for simple
  fonts (Type1, TrueType, CFF), hayro tries `ToUnicode` first, then the glyph
  name through the Adobe Glyph List, then `uniXXXX`/`uXXXX` names. For CID
  fonts (Type0), **only `ToUnicode`** is used. An Identity-H font without
  `ToUnicode` gives `None` for every glyph. Anchors in such text cannot be
  found, and this spike substitutes U+FFFD.
- The brief's synthetic fixtures use non-embedded standard-14 Helvetica with
  no ToUnicode and no `/Encoding`. Every glyph mapped correctly. For standard
  fonts with the default `embed-fonts` feature, hayro substitutes the bundled
  Foxit fonts (PDFium BSD licence). The `/` bbox matched Helvetica's AFM
  values exactly.
- In `World_Wide_Corp_lorem.pdf`, the embedded TrueType Helvetica and
  TrebuchetMS have **no ToUnicode** (`/Encoding /MacRomanEncoding`), and the
  Calibri fonts that carry `/sn1/` have ToUnicode with custom codes
  (`(!)`, `("#)` …). All 1487 glyphs mapped (`unmapped=0`), and so did every
  glyph in all 21 pinned PDFs.

## Cost

Release build, `World_Wide_Corp_lorem.pdf` (1 page, 1487 glyphs): **about
1.9 ms per page**. That is the average of 20 full `extract_glyphs` runs
(parse + interpret, 1.937 ms), and the single CLI run gave 2.13 ms. The
3-page `Term_Of_Service.pdf` takes 5–7 ms, about 2 ms per page.

## Caveats found (for Plan 1.4)

1. **Fill+stroke text is reported twice.** hayro calls `draw_glyph_run` once
   for fill and once for stroke (render modes 2 and 6). The spike drops a run
   identical to the previous run (same length and same first and last
   transforms). Production code needs a firmer rule.
2. **Invisible and clip-only text is reported** (`DrawMode::Invisible`). That
   is what anchor search wants, since anchors are often hidden text. Text in a
   hidden OCG is **not** reported, because hayro skips it.
3. **Annotation appearance streams are interpreted** with the default
   `RenderContent::all()`, so text in form-field appearances can match an
   anchor. Production code must decide on this (`RenderContent::PAGE`
   excludes them).
4. **The concatenation has no line or run separators.** `/sn` at the end of one
   line and `1/` at the start of the next would match. A production version
   should break text on large position jumps.
5. **Type3 glyphs** get a zero-height box (advance only), because their outline
   isn't reachable through the API. `advance_width` for Type3 may not be in
   1000-unit glyph space. Untested.
6. **Width of standard-14 glyphs.** The transform includes hayro's
   width-stretch factor and `advance_width()` returns the PDF/AFM width, so `w`
   could be off by the stretch ratio for substituted fonts. It was exact (3.336)
   for Helvetica `/`.
7. Vertical writing mode (`GlyphRun::writing_mode()`) is not handled.

## On FAIL, alternatives (not needed)

The spike passed. If hayro is rejected later, the candidates are pdf-rs text
extraction, or an original content-stream text walker built on lopdf. The walker
would track the text matrix, CTM and `/Widths`, and read FontDescriptor
`/Ascent` directly.
