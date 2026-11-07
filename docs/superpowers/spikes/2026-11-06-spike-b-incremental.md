# Spike B: stamp, flatten and incremental save with lopdf

- Date: 2026-11-06
- Plan: 1.0 (spikes), Task 3
- Code: `spikes/incremental` (throwaway)
- Toolchain: rustc 1.98.0; `lopdf` 0.47.0 (`default-features = false`);
  `hayro` 0.9.0 (page rendering in the corpus check); `anchors` (Spike A, as a
  dev-dependency, for glyph extraction in the tests)

## Verdict: PASS

Measured against the brief's criteria:

- All tests pass: the 4 from the brief plus 4 added ones (8 in total).
- The main corpus has 354 PDFs: 0 prefix failures, 0 re-parse failures and
  0 render failures. 338 files produced an update that passed every check,
  and the page-1 render of each output was byte-identical to the original's.
- 16 files were **refused**: `append_incremental` returned `Err` and wrote
  nothing. 14 of them are encrypted and 2 have a `startxref` that points at
  garbage. A refusal is not a prefix, re-parse or render failure, so it does
  not count against the criteria. It is still a capability gap, and Task 4
  inherits it (see "Gaps for Task 4"). If the controller counts refusals as
  failures, the verdict becomes FAIL.

Two deviations from the brief:

1. **`World_Wide_Corp_fields.pdf` has no AcroForm.** At every pinned commit
   it contains no `/AcroForm`, no `/Widget` and no `/Annots`. Its "fields" are
   DocuSign anchor strings in the page text, such as `/text1/` and `/c1/`. The
   flatten test therefore adds real AcroForm fields to this file with lopdf
   first: two text fields with `/V` values and `/AP` streams, plus a checked
   checkbox with an `/AS` state dictionary. It then flattens the result.
   Flattening was also run on four third-party or tool-produced AcroForm
   files (see "Flattening real AcroForms").
2. **The binary is `incremental-cli`, not `incremental`.** Cargo forbids a
   binary named `incremental`, because the name clashes with its own
   `target/<profile>/incremental` directory. The command is
   `cargo run --release -p incremental --bin incremental-cli -- check <dir>...`.

## What lopdf lacked

Not much. lopdf 0.47 already ships `IncrementalDocument`, which appends
objects and writes either a classic xref table or an xref stream, and it can
serialise any object (`lopdf::Writer::write_object`). The spike still uses its
own section writer of about 120 lines, for three reasons:

- `IncrementalDocument`'s edit model does not fit the brief's
  `FnOnce(&mut Document)` signature. You clone objects into a separate
  `new_document` and edit them there.
- Reading its source (not exercising it): it takes the section type from
  lopdf's parsed `reference_table` and `/Prev` from `xref_start`, not from the
  file's last `startxref`. It also sets `/Size` to `new_document.max_id + 1`.
  The spike instead keeps `/Size` at least the previous trailer's `/Size`, and
  drops the old section's keys from the copied trailer: `/XRefStm`, `/W`,
  `/Index` and `/Filter`. These are possible bugs, but they were **not
  tested**.
- The spike wanted the "only changed objects" rule to come from an explicit
  diff.

So **xref-stream writing for incremental sections was written in the
spike**, as the ruling allowed, even though lopdf has its own. lopdf has no
appearance-stream generation for form fields (see below), and no incremental
update for encrypted files through the plain `Document` API.

## Approach

### `append_incremental(original, edit)`

1. Find the last `startxref` in the original bytes and look at what sits at
   that offset. `xref` means a classic table. `N G obj` means an xref stream.
   This becomes `/Prev` and picks the kind of the new section.
2. Load with `Document::load_mem`. Refuse encrypted files, because the
   appended objects would be plaintext inside an encrypted file. Snapshot
   `doc.objects`.
3. Run `edit(&mut doc)`. Diff the object table against the snapshot. New or
   changed objects are written, and stream `/Length` is recomputed. Deleted
   objects become free entries with generation + 1. Object streams and xref
   streams (`/Type /ObjStm`, `/XRef`) are never carried over. An object that
   lived in an object stream is rewritten as a plain indirect object with a
   type-1 entry.
4. Copy the original bytes unchanged, adding one `\n` if the file does not
   already end in an EOL. Then write the objects, the new section, `startxref`
   and `%%EOF`.
   - Classic: `xref` with one subsection per contiguous id run, 20-byte
     entries, then `trailer` with the current trailer minus the section keys
     (`Prev XRefStm Size Type W Index Length Filter DecodeParms ...`), plus
     `/Size` and `/Prev`.
   - Stream: one new object (id = old `/Size`) whose dictionary is that same
     trailer plus `/Type /XRef /W [1 n 2] /Index [...]`. It is unfiltered, and
     its entries include the stream itself. `n` is the smallest byte width
     that holds the section offset.
   - A hybrid original (classic table with `/XRefStm`) gets a classic section
     without `/XRefStm`. Readers follow `/Prev` to the hybrid trailer.

### `stamp_text(pdf, page, x, y_top, text)`

- This is a full rewrite.
- It uses Helvetica 12 (Type1, WinAnsiEncoding, ASCII only), added under a
  fresh resource name.
- `(x, y_top)` is in the same top-left displayed-page frame as Spike A's
  `GlyphBox`: crop box origin, `/Rotate` applied, y down. `y_top` is the top
  of the capitals, so the baseline sits at `y_top + 0.718 × 12` (Helvetica's
  CapHeight).
- The point is mapped to raw user space for `/Rotate` 0, 90, 180 and 270. The
  text matrix rotates too, so the text reads upright as displayed.
- The page's inherited or shared `/Resources` is copied into the page before
  the font is added. Existing content is wrapped in `q … Q` (new
  `[q-stream, original…, Q+stamp]` `/Contents` array), so a CTM the original
  content leaves changed cannot move the stamp.

### `flatten_acroform(pdf)`

- For each page widget that is not Hidden or NoView, the spike picks `/AP /N`
  (or `/AP /N /<AS>` for state dictionaries). It then applies ISO 32000-1
  12.5.5: transform the form's `/BBox` by its `/Matrix`, map that box onto
  `/Rect`, and draw the result with `q a 0 0 d e f cm /SxFlatN Do Q` after the
  `q`-wrapped original content.
- Widgets are removed from `/Annots`, and the key is dropped when the array
  ends up empty. Other annotations are kept. `/AcroForm` is removed from the
  catalog, `prune_objects()` drops the orphaned field objects, and the file is
  saved with a full rewrite.
- **Widgets without a usable appearance are removed without drawing.** The
  spike does not synthesise appearances from `/V` + `/DA`.

## Tests (`cargo test -p incremental`)

| Test | Checks |
|------|--------|
| `incremental_keeps_prefix` (brief) | `World_Wide_Corp_lorem.pdf` + Info edit: the original is an exact prefix |
| `incremental_output_reparses` (brief, strengthened) | lopdf reloads the output with the same page count and the new Info value, `xref_recovery == None`, `xref_section_count == 2`, and it also loads with `strict: true` |
| `stamped_text_is_extractable` (brief) | Stamp `SIGNED-OK` at (100, 200) on page 1. `anchors::extract_glyphs` finds it once at x ±0.5 and y_top ±1.5 pt, and the original text is still there |
| `flatten_removes_acroform` (brief; fixture augmented, see deviation 1) | No `/AcroForm`, no `/Widget` annotations, both values found exactly once at the expected positions, the checkbox on-state `X` drawn, and the page's own text intact |
| `incremental_writes_only_changed_objects_and_prev` (added) | The appended tail holds exactly 1 object, a classic `xref`, `/Prev` and `%%EOF` |
| `incremental_on_xref_stream_original_writes_xref_stream` (added) | The original was re-saved by lopdf with object streams and an xref stream. The tail has `/XRef` and no classic table, and the output reparses |
| `incremental_chains_twice` (added) | Two updates in a row: prefix kept, and both edits visible |
| `stamped_text_on_rotated_page_reads_at_displayed_position` (added) | On a `/Rotate 90` page, the stamp lands at the displayed (x, y_top) and reads left to right |

hayro's `interpret_page` also draws widget appearance streams, so
`extract_glyphs` sees field values before flattening too. The flatten test
asserts this, and asserts that the values are found exactly once afterwards,
when no widgets remain. So the value really comes from the page content.

## Corpus check

`incremental-cli check <dir>...` runs `append_incremental` with an Info-only
edit on each file: it adds `/SpikeB (incremental)` to `/Info`, or creates
`/Info`. No page object changes. Each output is then checked for the
following:

- **prefix:** `out[..orig.len()] == orig`
- **re-parse (lopdf):**
  - the output loads with the same page count and the new `/Info` key
  - lopdf reads it from the new `startxref`
    (`xref_start == new section offset`)
  - it needs no xref recovery when the original needed none
  - it loads with `strict: true` when the original does
- **render (hayro):** `Pdf::new` succeeds, the page count matches, and page 1
  renders at 0.5× to a pixmap **byte-identical** to the original's page 1.
  Panics are caught and counted as failures.

The original is checked first. Files where lopdf cannot load the original
(`BASELINE_LOAD_FAIL`) or hayro cannot render it (`BASELINE_RENDER_FAIL`) are
classified as such, because the spike cannot corrupt what was already
unreadable. The output of a `BASELINE_RENDER_FAIL` file is still checked for
prefix and lopdf.

Run time: about 1.8 s for 354 files (release build).

### Sources and licences

None of these files is committed. They live in `spikes/.cache/corpus/`
(git-ignored).

| Set | Files | Source | Licence |
|-----|------:|--------|---------|
| `docusign/` | 8 | Unique PDFs (by MD5; 21 copies) from the 4 pinned `code-examples-*` repos | MIT (pinned commits, global constraints) |
| `generated/` | 14 | 8 × lopdf `save_modern` re-saves of the DocuSign files (object streams + xref stream); 3 × LibreOffice 26.8.2 from spike-written HTML/TXT, one with exported form fields; 1 × Chromium 156 `--print-to-pdf` (Skia); 1 × Inkscape 1.4.4 (cairo); 1 × rsvg-convert 2.63.4 (cairo) | Our own inputs; outputs are ours (derived from MIT files for the lopdf set) |
| `hayro/` | 332 | hayro repo @ `99b8172b` `tests/pdfs/{custom,text,other}` | The repo and its `tests/` are MIT OR Apache-2.0 (`tests/LICENSE-*`). The README says the files are collected from hayro's issue tracker, pdf.js (Apache-2.0) and PDFBox (Apache-2.0) reports. Copyright in individual files may rest with the original reporters, so they were used locally only |
| `hayro-load/` (informational) | 93 | Same repo, `tests/pdfs/load`: fuzzer and crash-regression files, mostly malformed on purpose | Same as above |

`qpdf` is not installed, so its test suite was not used. Poppler `pdfinfo` and
`pdftotext` were run once, as black-box tools, to survey the fixtures. Their
source was not read, and they play no part in the check.

### Results: main corpus (354 files)

| Status | Count |
|--------|------:|
| OK (prefix + lopdf + hayro, pixel-identical page 1) | 338 |
| PREFIX_FAIL | 0 |
| REPARSE_FAIL | 0 |
| RENDER_FAIL / RENDER_DIFF | 0 |
| BASELINE_LOAD_FAIL / BASELINE_RENDER_FAIL | 0 |
| REFUSED | 16 |

Per set: docusign 8/8 OK, generated 14/14 OK, hayro 316/332 OK (16 refused).

What the 338 OK files exercised (Review Focus 2):

- 28 whose last section is an **xref stream**: 8 lopdf, inkscape, rsvg and
  18 hayro. Each got an xref-stream update.
- 30 with **object streams**, including objects such as the Info dictionary
  or the catalog that lived inside an object stream and were rewritten as
  plain objects.
- 1 **hybrid-reference** file (`custom__font_truetype_slow_post_lookup.pdf`,
  table + `/XRefStm`).
- 10 that already had **2–3 revisions** (`/Prev` chains).
- 6 whose **original needed xref repair** in lopdf (3 `OffsetCorrected`,
  3 `Reconstructed`). The output loads to the same degree, but its `/Prev`
  points at the original's broken section. A strict reader would reject these
  files before and after. Task 4 should refuse such inputs, or normalise them
  with a full rewrite, instead of sealing them as they are.

The 16 refusals:

- **14 encrypted** files: the RC4 40/128, AES-128/256 and AES-256-hardened
  variants, crypt filters, the `password_*` files, an encrypted catalog in an
  object stream, and encrypted metadata in an object stream.
  `append_incremental` refuses them on purpose. lopdf decrypts on load with
  the empty user password, so the appended objects would be plaintext inside
  an encrypted file. lopdf's own `IncrementalDocument` does re-encrypt
  appended objects through its retained `EncryptionState`. The spike did not
  wire that in.
- **2 broken `startxref`** files (`flate_predictor_bpc_1.pdf`,
  `flate_predictor_invalid.pdf`): the offset points at neither `xref` nor an
  object, and lopdf can only reconstruct the table. No valid `/Prev` exists,
  so the spike refuses.

### Results: `hayro-load` fuzz set (93 files, informational)

| Status | Count |
|--------|------:|
| BASELINE_LOAD_FAIL (lopdf cannot load the original) | 64 |
| BASELINE_RENDER_FAIL (hayro cannot open the original; output still passed prefix + lopdf) | 5 |
| REFUSED (no or broken `startxref`, encrypted) | 6 |
| OK | 18 |
| PREFIX / REPARSE / RENDER failures | 0 |

## Flattening real AcroForms

`incremental-cli flatten` was run on every AcroForm file found, and each page
1 was rendered by hayro before and after (`incremental-cli compare`; hayro
draws widget appearances itself):

| File | Result |
|------|--------|
| hayro `annotation_checkbox.pdf` | AcroForm and widgets gone, 0 differing pixels |
| hayro `andler-optimal-lot-size.pdf` (3 pages) | Gone, 0 differing pixels, 589 glyphs before and after |
| hayro `animated-distributions.pdf` (2 pages) | Gone, 0 differing pixels, 389 glyphs before and after |
| LibreOffice `webform.pdf` (text fields `ALPHA-LO-VALUE`, `BRAVO-LO-VALUE`, a checkbox) | Gone, 0 differing pixels, **but the values are not visible before or after** |

The LibreOffice file shows the real gap:

- LibreOffice writes `/NeedAppearances true` with empty text appearances
  (`/Tx BMC EMC`).
- Its checkbox has `/AS /Yes` but appearance states `/on` and `/Off`.

A viewer that honours `NeedAppearances` shows the values. Flattening as
specified ("draw each field's appearance stream") draws nothing, because there
is nothing to draw. Real flattening for signxline must synthesise text-field
appearances from `/V` + `/DA` (font, size, quadding, comb and multiline).
Spike B does not do this.

## Gaps for Task 4 (sealing) and Plans 1.4 and 1.6

1. **Encrypted originals.** Either re-encrypt appended objects, as
   `IncrementalDocument` does, or decide that signxline rejects encrypted
   uploads. This needs a decision.
2. **Originals whose xref needs repair.** Refuse them, or full-rewrite them
   once at upload time, before any incremental seal.
3. **Appearance synthesis** for `NeedAppearances` forms, before flattening.
4. **Stamping is a full rewrite.** A stamp made after an earlier seal would
   break that seal. To keep earlier revisions, stamping must go through
   `append_incremental`. This is easy: the edits are plain `Document`
   changes. The ordering decision is "stamp/flatten (full rewrite) → seal
   (incremental)".
5. **Only ASCII text** in `stamp_text`. Non-Latin signer names need an
   embedded font with `ToUnicode`.
6. The new xref stream is **unfiltered**. That is valid but larger. It should
   be Flate in production.

## Reproduce

```bash
bash spikes/fetch-fixtures.sh
cd spikes
cargo test -p incremental
# corpus (after copying the sources listed above into .cache/corpus/<set>/)
cargo run --release -p incremental --bin incremental-cli -- check \
  .cache/corpus/docusign .cache/corpus/generated .cache/corpus/hayro
```
