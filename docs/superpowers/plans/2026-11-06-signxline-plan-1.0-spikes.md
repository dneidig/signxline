# Plan 1.0 — Spikes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Prove or disprove, with throwaway code, the four technical bets
that sub-project 1 rests on. Each bet ends with a recorded PASS or FAIL.
The four bets:

1. hayro gives glyph positions precise enough for anchor tabs.
2. lopdf can stamp, flatten and save incrementally without corrupting
   real PDFs.
3. A PAdES B-B seal built from RustCrypto passes pyHanko.
4. All four DocuSign SDK example suites can be pointed at a non-DocuSign
   server through isolated DNS and a test CA.

The plan also lands the repository's legal files first, because the
spikes run DocuSign SDK code.

**Architecture:** spike code lives in `spikes/`, a separate Cargo workspace
excluded from the product workspace. It is never imported by product
crates, and it is deleted or archived when sub-project 1 finishes. What
carries forward is each spike's *record*. Product code in plans 1.1 and
later is written fresh.

**Tech Stack:** Rust 1.98 (stable), hayro-interpret 0.9, lopdf 0.47,
cms 0.3 (pre-release; fall back to 0.2.3 if the 0.3 line won't build),
x509-cert 0.3, p256 0.14, rcgen 0.14, axum 0.8, pyHanko (Python, a tool
only), Docker Compose, Node 22+, Python 3.12+, JDK 17+, .NET 8+.

**Spec:** `docs/superpowers/specs/2026-11-06-signxline-sp1-core-api-design.md`
(the design) and its parents
`docs/superpowers/specs/2026-11-06-signxline-roadmap-design.md` (the
roadmap) and `docs/superpowers/specs/2026-11-06-signxline-breakdown-estimates.md`.

## Global Constraints

- Licence: everything written here is Apache-2.0. Dependencies must be
  Apache-2.0, MIT, BSD-2/3, ISC, Zlib, Unicode-3.0, or file-level MPL-2.0
  (roadmap §5.4).
- Clean room (roadmap §5):
  - no DocuSign web app or signing-page capture
  - no reading or adapting AGPL/GPL PDF code (iText, MuPDF, Ghostscript)
  - no observation of live DocuSign behaviour without the maintainer's
    prior approval
- DocuSign repositories are used only at these pinned commits (MIT):
  - `code-examples-node` @ `079c5eb22f931932bc4480d14843071d3a3f2d01`
  - `code-examples-python` @ `1795aa630c9159c6138f67cdf9a4405a5547aea1`
  - `code-examples-java` @ `e9aa39ed167cc743486cf0138a1270b884a0cbc5`
  - `code-examples-csharp` @ `523695c846123b74ba4deefbef1715c5022414ff`
- The pinned repositories are cloned at run time into `spikes/.cache/`
  (git-ignored). Their files are never committed, and their source is
  never modified.
- The test CA and the host mapping for `account-d.docusign.com` and
  `demo.docusign.net` exist only inside the spike's Docker network. They
  are generated per run and never committed (design §15.2).
- Coordinates: DocuSign positions are top-left-origin pixels at 72 DPI,
  which equal PDF points with y flipped (design §8). Spikes report both
  raw PDF user-space values and converted top-left values.
- A spike record states PASS or FAIL against the criteria written in its
  task. "Mostly works" is FAIL with notes.

## Review Focus

1. **Glyphs drawn under a rotated or scaled CTM** (a rotated page, text in
   a scaled form XObject). The anchor position must still come out in
   unrotated page space. Task 2 adds `rotated_page_anchor_position`.
2. **Real-world PDFs with object streams and xref streams.** An
   incremental save must keep the original bytes as an exact prefix.
   Task 3 runs the prefix check on every corpus file, not just the
   synthetic one.
3. **The signature `/Contents` placeholder is too small for the CMS
   blob.** The signer must fail with a clear error instead of writing a
   truncated signature. Task 4 adds `placeholder_too_small_is_error`.
4. **An SDK sends the JWT `aud` with a scheme or a port** (`https://host`
   or `host:443`). The spike must record the exact value per SDK, not
   assume it. Task 5's stub logs the raw `aud`.
5. **The Java or .NET runtime ignores the extra CA** (wrong truststore
   path, cached system store). This shows up as a TLS failure, which must
   be reported as a FAIL, not as "SDK incompatible". Task 5 checks the
   TLS handshake separately before running the suite.

---

### Task 1: Repository legal files and spike workspace

**Files:**
- Create: `LICENSE`: the Apache License 2.0 text, verbatim from
  https://www.apache.org/licenses/LICENSE-2.0.txt
- Create: `NOTICE`:
  - the project copyright line (`Copyright 2026 The signxline Authors`)
  - attribution for `docusign/OpenAPI-Specifications` (MIT, cite its LICENSE)
  - attribution for the DocuSign `code-examples-*` repositories (MIT), as
    test inputs fetched at run time
- Create: `CLEAN_ROOM.md`: roadmap §5 restated as policy, structured like
  zeroauthy's `CLEAN_ROOM.md` (https://github.com/occupysaas/zeroauthy).
  Sections:
  - Permitted sources
  - Behaviour testing against a DocuSign developer account (not
    authorised by default)
  - Open-source DocuSign code
  - Prohibited
  - Provenance
  - Contributor attestation

  The header line reads `DO NOT EDIT THIS FILE WITHOUT PERMISSION FROM
  MAINTAINER!`.
- Create: `.github/pull_request_template.md`: Summary, a Clean-room
  checklist (three boxes mirroring zeroauthy's, with DocuSign
  substituted), and Testing.
- Create: `spikes/Cargo.toml`: a workspace whose members are
  `anchors`, `incremental`, `pades`, `sdkstub`.
- Create: `spikes/README.md`: what the spikes are, that they are
  throwaway, and how to run each one.
- Create: `spikes/fetch-fixtures.sh`: clones the four pinned repos into
  `spikes/.cache/<name>` with `git clone --filter=blob:none` and checks
  out the pinned SHA. It is idempotent: if the checkout is already at the
  SHA, it skips.
- Modify: `.gitignore`: add `spikes/.cache/` and `spikes/target/`.

- [ ] **Step 1:** Write the files above. `CLEAN_ROOM.md` must contain these
  exact rules from roadmap §5.3:
  - "The builder must never observe on their own initiative."
  - Authorisation is recorded with a date in this file and names whose
    account is used.
  - DocuSign repositories without an open-source licence (`code-examples-go`,
    `code-examples-curl`, the mobile SDKs) are not used.
- [ ] **Step 2:** Run `bash spikes/fetch-fixtures.sh` twice.
  Expected: the first run clones four repos. The second prints
  `already at <sha>` four times. Then
  `git -C spikes/.cache/code-examples-node rev-parse HEAD` prints
  `079c5eb22f931932bc4480d14843071d3a3f2d01`.
- [ ] **Step 3:** Run `git status --porcelain`.
  Expected: no paths under `spikes/.cache/`.
- [ ] **Step 4: Commit**

```bash
git add LICENSE NOTICE CLEAN_ROOM.md .github .gitignore spikes/Cargo.toml spikes/README.md spikes/fetch-fixtures.sh
git commit -m "chore: licence, notice, clean-room policy, spike workspace"
```

### Task 2: Spike A — anchor text positions with hayro

**Files:**
- Create: `spikes/anchors/Cargo.toml` (deps: `hayro-interpret = "0.9"`,
  `hayro-syntax = "0.9"`, `lopdf = "0.47"` for building fixtures)
- Create: `spikes/anchors/src/lib.rs`
- Create: `spikes/anchors/src/main.rs`: CLI
  `anchors <pdf> <needle>`, printing one line per match:
  `page=<n> x=<f> y_top=<f> w=<f> h=<f>`
- Create: `spikes/anchors/tests/positions.rs`
- Create: `docs/superpowers/spikes/2026-11-06-spike-a-anchors.md` (the record)

**Interfaces:**
- Produces (spike-local, for the record only):
  - `pub struct GlyphBox { pub ch: String, pub page: u32, pub x: f32, pub y_top: f32, pub w: f32, pub h: f32 }`
  - `pub fn extract_glyphs(pdf: &[u8]) -> Result<Vec<GlyphBox>, String>`
  - `pub fn find_anchor(glyphs: &[GlyphBox], needle: &str, case_sensitive: bool) -> Vec<GlyphBox>`

  `find_anchor` returns the box of the first glyph of each match.

- [ ] **Step 1: Write failing tests** in `tests/positions.rs`. Each test
  builds its own PDF with lopdf. Every page is US Letter, 612×792. The
  font is a standard-14 Helvetica `/F1`, and text is placed with
  `BT /F1 12 Tf <x> <y> Td (<text>) Tj ET`.

```rust
#[test] fn simple_anchor_position() {
    // text "/sn1/" at Td 100 700 on page 1
    let m = find_anchor(&extract_glyphs(&pdf_with_text(&[(1, 100.0, 700.0, "Sign: /sn1/")])).unwrap(), "/sn1/", false);
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].page, 1);
    // "Sign: " advance in Helvetica 12pt: (667+222+556+556+278+278)/1000*12 = 30.684pt
    assert!((m[0].x - 130.684).abs() < 1.0);
    // top-left y = 792 - (700 + cap/ascender height); accept the glyph box top within ±2pt of 792-700-8.6
    assert!((m[0].y_top - 83.4).abs() < 2.0);
}
#[test] fn multiple_occurrences_and_pages() { /* "/sn1/" twice on page 1, once on page 3 → 3 matches, pages [1,1,3] */ }
#[test] fn case_insensitive_default() { /* "/SN1/" matches needle "/sn1/" when case_sensitive=false, not when true */ }
#[test] fn split_across_tj_operators() { /* "(/sn) Tj (1/) Tj" on one line → 1 match */ }
#[test] fn rotated_page_anchor_position() { /* page /Rotate 90 → y_top/x reported in the rotated (displayed) page frame; assert the documented mapping */ }
```

- [ ] **Step 2:** Run `cargo test -p anchors`.
  Expected: FAIL (the functions don't exist yet).
- [ ] **Step 3: Implement `extract_glyphs`.** Use a hayro-interpret
  `Device` whose `draw_glyph_run` walks the run's positioned glyphs. For
  each glyph it records `as_unicode()`, plus a box from
  `PositionedGlyph::transform()` combined with the page's initial
  transform (page box and `/Rotate`). The other `Device` methods are
  no-ops. `find_anchor` concatenates glyph characters per page in drawing
  order and does a substring search. Use lowercase comparison when
  `case_sensitive` is false.
- [ ] **Step 4:** Run `cargo test -p anchors`.
  Expected: all 5 tests PASS.
- [ ] **Step 5: Run against the real fixtures.**
  - `cargo run -p anchors -- .cache/code-examples-node/demo_documents/World_Wide_Corp_lorem.pdf /sn1/`
  - the same for `World_Wide_Corp_fields.pdf`

  Expected: at least one match in `World_Wide_Corp_lorem.pdf`. Paste the
  printed lines into the record.
- [ ] **Step 6: Write the record.**
  - The verdict is PASS when all tests pass and the real fixture yields
    matches.
  - Note hayro's handling of fonts without `ToUnicode`.
  - Note the cost (ms per page) measured on `World_Wide_Corp_lorem.pdf`.
  - On FAIL, name the alternative to try (pdf-rs text extraction, or an
    original content-stream text walker built on lopdf).
- [ ] **Step 7: Commit**

```bash
git add spikes/anchors docs/superpowers/spikes/2026-11-06-spike-a-anchors.md
git commit -m "spike: hayro glyph positions for anchor tabs"
```

### Task 3: Spike B — stamp, flatten and incremental save with lopdf

**Files:**
- Create: `spikes/incremental/{Cargo.toml,src/lib.rs,src/main.rs,tests/incremental.rs}`
- Create: `docs/superpowers/spikes/2026-11-06-spike-b-incremental.md`

**Interfaces:**
- Produces (spike-local):
  - `pub fn stamp_text(pdf: &[u8], page: u32, x: f32, y_top: f32, text: &str) -> Result<Vec<u8>, String>` (full rewrite)
  - `pub fn flatten_acroform(pdf: &[u8]) -> Result<Vec<u8>, String>` (draws each field's appearance stream into its page, then removes `/AcroForm` and the widget annotations)
  - `pub fn append_incremental(original: &[u8], edit: impl FnOnce(&mut lopdf::Document)) -> Result<Vec<u8>, String>`

  `append_incremental` writes only changed or new objects plus a new xref
  section and trailer with `/Prev`.

- [ ] **Step 1: Write failing tests.**

```rust
#[test] fn incremental_keeps_prefix() { let o = fixture(); let n = append_incremental(&o, |d| add_info_key(d)).unwrap(); assert_eq!(&n[..o.len()], &o[..]); }
#[test] fn incremental_output_reparses() { /* lopdf::Document::load_mem(&n) ok, and page count unchanged */ }
#[test] fn stamped_text_is_extractable() { /* stamp "SIGNED-OK" on page 1, then anchors::extract_glyphs finds it (dev-dependency on ../anchors) */ }
#[test] fn flatten_removes_acroform() { /* World_Wide_Corp_fields.pdf → no /AcroForm in catalog, no /Widget annots, field values visible to extract_glyphs */ }
```

- [ ] **Step 2:** Run `cargo test -p incremental`.
  Expected: FAIL.
- [ ] **Step 3:** Implement the three functions.
  `append_incremental` must handle originals with xref streams: write the
  new section as an xref stream when the original's last section was one,
  and as a classic table otherwise.
- [ ] **Step 4:** Run `cargo test -p incremental`.
  Expected: PASS.
- [ ] **Step 5: Corpus check.**
  - The CLI `incremental check <dir>` runs `append_incremental`
    (a no-op Info edit) on every `*.pdf` under the directory.
  - For each file it checks the prefix property, re-parses the output
    with lopdf, and renders page 1 with `hayro` to make sure it doesn't
    error.
  - Run it on `spikes/.cache/*/` (all the example repos' PDFs) plus
    whatever PDFs `qpdf`'s test suite or any public-domain sources
    provide. Aim for at least 30 files. Record the count and the
    failures.
- [ ] **Step 6: Record.** The verdict is PASS when the tests pass and the
  corpus has 0 prefix failures and at most 2 re-parse or render failures,
  each explained. Note what lopdf lacked, for example xref-stream
  writing, if it had to be added in the spike.
- [ ] **Step 7: Commit**

```bash
git add spikes/incremental docs/superpowers/spikes/2026-11-06-spike-b-incremental.md
git commit -m "spike: lopdf stamping, flattening, incremental save"
```

### Task 4: Spike C — PAdES B-B seal validated by pyHanko

**Files:**
- Create: `spikes/pades/{Cargo.toml,src/lib.rs,src/main.rs,tests/pades.rs}`
- Create: `spikes/pades/validate.sh`: runs pyHanko in a throwaway venv
  under `spikes/.cache/venv`, with `pip install 'pyHanko[pkcs11,image-support,opentype]'`
  pinned to the current release.
- Create: `docs/superpowers/spikes/2026-11-06-spike-c-pades.md`

**Interfaces:**
- Produces (spike-local):
  - `pub struct SealKey { pub cert_der: Vec<u8>, pub chain_der: Vec<Vec<u8>>, pub key: p256::ecdsa::SigningKey }`
  - `pub fn test_ca_and_seal_key() -> (Vec<u8> /*ca cert pem*/, SealKey)`, which uses rcgen to make a self-signed P-256 CA and a leaf certificate with `digitalSignature` and `nonRepudiation` key usage
  - `pub fn seal(pdf: &[u8], key: &SealKey, placeholder_bytes: usize) -> Result<Vec<u8>, SealError>`
  - `pub enum SealError { PlaceholderTooSmall { needed: usize, have: usize }, Pdf(String), Cms(String) }`

- [ ] **Step 1: Write failing tests.**

```rust
#[test] fn byte_range_covers_all_but_contents() { /* parse /ByteRange [0 a b c]: a+gap == b, b+c == file len, gap == 2*placeholder+2 */ }
#[test] fn cms_digest_matches_byte_range() { /* re-hash ranges with SHA-256, compare with the messageDigest signed attribute */ }
#[test] fn has_signing_certificate_v2() { /* the signed attrs contain OID 1.2.840.113549.1.9.16.2.47 */ }
#[test] fn subfilter_is_etsi_cades_detached() { /* the sig dict has /SubFilter /ETSI.CAdES.detached */ }
#[test] fn placeholder_too_small_is_error() { assert!(matches!(seal(&pdf, &k, 64), Err(SealError::PlaceholderTooSmall{..}))); }
```

- [ ] **Step 2:** Run `cargo test -p pades`.
  Expected: FAIL.
- [ ] **Step 3: Implement `seal`.**
  - Add the signature field and dictionary through `incremental::append_incremental`
    (path dependency). Use `/Filter /Adobe.PPKLite`, `/SubFilter /ETSI.CAdES.detached`,
    `/Contents <00…>` sized `placeholder_bytes` and `/ByteRange` with fixed-width
    placeholders.
  - Patch `/ByteRange` in place, then hash the ranges.
  - Build a CMS SignedData with the `cms` crate. It is detached, and its
    signed attributes are `contentType`, `messageDigest` and
    `signingCertificateV2`. No `signingTime` is included, per PAdES
    baseline.
  - Sign with ECDSA P-256 / SHA-256, and hex-write the result into
    `/Contents`.
- [ ] **Step 4:** Run `cargo test -p pades`.
  Expected: PASS.
- [ ] **Step 5: Validate externally.**
  - `cargo run -p pades -- seal <in.pdf> <out.pdf> <ca.pem>` on
    `World_Wide_Corp_lorem.pdf`
  - then `bash spikes/pades/validate.sh out.pdf ca.pem`, which runs
    `pyhanko sign validate --pretty-print --trust ca.pem out.pdf`

  Expected output contains `INTACT`, `TRUSTED` and a PAdES baseline level
  of `B-B`. Paste the summary lines into the record.
- [ ] **Step 6: Record.**
  - The verdict is PASS when pyHanko reports intact, trusted and B-B.
  - Record which `cms` version worked and any RustCrypto API gaps.
  - Record whether the seal was also checked on the Spike B output of
    `World_Wide_Corp_fields.pdf` after flattening.
- [ ] **Step 7: Commit**

```bash
git add spikes/pades docs/superpowers/spikes/2026-11-06-spike-c-pades.md
git commit -m "spike: PAdES B-B seal validated by pyHanko"
```

### Task 5: Spike D — SDK example suites against a stub on isolated DNS

**Files:**
- Create: `spikes/sdkstub/{Cargo.toml,src/main.rs}`: an axum HTTPS stub
  that answers:
  - `POST /oauth/token`: logs the raw form body and the decoded JWT
    claims (header and payload only; the signature isn't verified), and
    returns `{"access_token":"stub","token_type":"Bearer","expires_in":3600}`
  - `GET /oauth/userinfo`: returns one account with
    `account_id = "00000000-0000-0000-0000-000000000001"`,
    `is_default: true`, `account_name: "Spike"` and
    `base_uri: "https://demo.docusign.net"`, plus `sub`, `name` and `email`
  - `POST /restapi/v2.1/accounts/{accountId}/envelopes`: logs the body
    and returns `201 {"envelopeId":"11111111-1111-1111-1111-111111111111","status":"sent","statusDateTime":"2026-11-06T00:00:00.0000000Z","uri":"/envelopes/11111111-1111-1111-1111-111111111111"}`
  - `POST …/envelopes/{id}/views/recipient`: returns `201 {"url":"https://demo.docusign.net/spike-signing"}`
  - any other path: logs it and returns `404 {"errorCode":"SPIKE_NOT_IMPLEMENTED","message":"spike"}`

  Response shapes come from the MIT spec definitions
  (`envelopeSummary`, `viewUrl`) and the documented userinfo response.
- Create: `spikes/sdkstub/gen-ca.sh`: generates a CA and a leaf cert with
  `openssl` for SANs `account-d.docusign.com` and `demo.docusign.net`,
  into `spikes/.cache/ca/`
- Create: `spikes/sdkstub/compose.yaml`:
  - the `stub` service on the internal network `spikenet`
    (`internal: true`, no internet route), with network aliases
    `account-d.docusign.com` and `demo.docusign.net`
  - one runner service per language (`node`, `python`, `java`, `csharp`)
    on `spikenet`, mounting the pinned repo read-only plus the CA
- Create: `spikes/sdkstub/run-<lang>.sh`, one per language. Each one:
  1. writes the example's own config file or environment variables
     (integration key `22222222-2222-2222-2222-222222222222`, user GUID
     `33333333-3333-3333-3333-333333333333`, a generated RSA private key,
     signer `signer@example.test`) into a scratch copy outside the
     read-only mount;
  2. sets the CA trust:
     - Node: `NODE_EXTRA_CA_CERTS`
     - Python: `REQUESTS_CA_BUNDLE` and `SSL_CERT_FILE`
     - Java: `keytool -importcert` into a temporary truststore, passed as
       `-Djavax.net.ssl.trustStore`
     - .NET: copy into `/usr/local/share/ca-certificates`, then
       `update-ca-certificates`
  3. runs a TLS pre-check, `curl --cacert ca.pem https://account-d.docusign.com/oauth/userinfo`
     (Review Focus 5);
  4. runs only the embedded-signing test of that language's suite:
     - Node: `npx mocha test/envelopeTests.js -g "sendEnvelopeForEmbeddedSigning"`
     - Python: `python -m pytest app/tests/esign_tests.py -k embedded`
     - Java: `mvn -q -Dtest=EmbeddedSigningTest test`
     - C#: `dotnet test launcher-csharp.Tests --filter EmbeddedSigning`

  Dependency installs need the internet. Run them in a build stage on the
  default network, then run the tests on `spikenet`.
- Create: `docs/superpowers/spikes/2026-11-06-spike-d-sdk-hosts.md`

- [ ] **Step 1:** Run `bash spikes/sdkstub/gen-ca.sh && docker compose -f spikes/sdkstub/compose.yaml build`.
  Expected: four runner images and the stub image build.
- [ ] **Step 2:** Run `docker compose -f spikes/sdkstub/compose.yaml run --rm node bash /spike/run-node.sh`.
  Expected:
  - the TLS pre-check prints the userinfo JSON
  - the stub log shows `POST /oauth/token` (with the `aud` claim),
    `GET /oauth/userinfo`, `POST …/envelopes` and `POST …/views/recipient`
  - mocha reports the test passing, or failing only on an assertion about
    response content beyond the stub's canned values
- [ ] **Step 3:** Repeat Step 2 for `python`, `java` and `csharp`.
- [ ] **Step 4: Record.** For each language, fill in a table row:
  - SDK version
  - the URL the token call used
  - the raw `aud`
  - the JWT `alg`
  - the `scope` value
  - whether the userinfo `base_uri` or the hard-coded `BASE_PATH` was
    used for REST calls
  - the trust mechanism that worked
  - PASS or FAIL

  The overall verdict is PASS when all four reach `POST …/views/recipient`.
  For a FAIL, record the exact blocker and which fallback from roadmap
  §9.1 would address it.
- [ ] **Step 5: Commit**

```bash
git add spikes/sdkstub docs/superpowers/spikes/2026-11-06-spike-d-sdk-hosts.md
git commit -m "spike: DocuSign SDK example suites against stub via isolated DNS"
```

### Task 6: Spike verdicts and design feedback

**Files:**
- Create: `docs/superpowers/2026-11-06-plan-1.0-implementation-record.md`:
  a table with each spike, its verdict, a link to its record, and the
  consequence for later plans
- Create: `docs/compat/decisions.md`: the header and template copied in
  structure from zeroauthy's, plus entries:
  - **D-0001:** test-network host mapping, using the design §15.2 limits
    and Spike D's per-language trust mechanisms
  - **D-0002:** coordinate units, using the mapping Spike A confirmed
    (including `/Rotate`)
- Modify (only when a spike FAILED):
  - `docs/superpowers/specs/2026-11-06-signxline-sp1-core-api-design.md`
    §4.4 of the roadmap or §8/§10/§15.2 of the design: replace the failed
    choice with the alternative named in the record, and mark the change
    `(revised after Plan 1.0)`

- [ ] **Step 1:** Write the record and the decisions.
- [ ] **Step 2:** If any spike FAILED, stop and report to the maintainer
  before Plan 1.1 starts. Give the failed bet, the proposed alternative,
  and its estimate impact. Don't edit the design until they agree.
- [ ] **Step 3: Commit**

```bash
git add docs/superpowers/2026-11-06-plan-1.0-implementation-record.md docs/compat/decisions.md docs/superpowers/specs
git commit -m "docs: Plan 1.0 spike verdicts, D-0001, D-0002"
```
