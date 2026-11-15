# Compatibility Decisions

Behaviors not specified by public documentation, and how signxline resolves
them. Each entry: context, sources consulted, decision, rationale.

D-0003 to D-0006 are reserved by design §16 for later plans and are not yet
written: D-0003 tab default sizes, D-0004 recycle-bin semantics edge cases,
D-0005 ignored request fields, D-0006 error codes where the docs list none.

From D-0100 on, IDs are taken from blocks, so parallel branches don't
collide: Plan N.M owns D-0NM0 to D-0NM9. See
[docs/paths/README.md](../paths/README.md#decision-ids).

<!-- Template:
## D-0001: <title>
- **Context:**
- **Sources:**
- **Decision:**
- **Rationale:**
-->

## D-0001: Test-network host mapping and per-language trust

- **Context:** DocuSign's MIT example suites hard-code
  `account-d.docusign.com` (OAuth) and `https://demo.docusign.net/restapi`
  (REST), and their source must not change. Design §15.2 and roadmap §9.1
  fallback 3 run them in containers on a private network whose DNS maps those
  names to the signxline test instance, which serves a certificate from a
  throwaway test CA. Each language needs its own way to trust that CA, and
  the prescribed ones did not all work.
- **Sources:** `docs/superpowers/spikes/2026-11-06-spike-d-sdk-hosts.md`;
  design §15.2; pinned example commits node `079c5eb2`, python `1795aa63`,
  java `e9aa39ed`, csharp `523695c8`; Python SDK `docusign-esign` 5.4.0
  `client/api_response.py` (urllib3 pool built with
  `ca_certs=certifi.where()`); Java pinned pom (`junit-jupiter-api` without
  `junit-jupiter-engine`, surefire 2.22.2).
- **Decision:** The mapping and the test CA exist only inside the test
  containers, are generated per run, are never committed, are never offered
  outside tests, and signxline never presents those names anywhere else.
  Trust mechanisms:
  - Node: `NODE_EXTRA_CA_CERTS`.
  - Python: append the test CA to the container's certifi bundle
    (`site-packages/certifi/cacert.pem`). `REQUESTS_CA_BUNDLE` and
    `SSL_CERT_FILE` are ignored by the SDK and fail with
    `CERTIFICATE_VERIFY_FAILED`.
  - Java: a PKCS12 truststore via `-Djavax.net.ssl.trustStore` on the test
    JVM.
  - .NET: the container's system store (`update-ca-certificates`).

  Java also runs the unmodified, compiled example tests with the JUnit
  Platform Console Launcher (1.8.2, matching the managed jupiter-api 5.8.2),
  because `mvn -Dtest=... test` runs 0 tests on the pinned pom.
- **Rationale:** Appending to the certifi bundle is container TLS
  configuration inside fallback 3, not a source change. The console launcher
  is a harness runner choice over unmodified compiled tests, so "unmodified"
  holds. Both were observed passing in Spike D; Node and Java need
  `demo.docusign.net` mapped as well because they use a hard-coded REST base.

## D-0002: Coordinate units and rotated pages

- **Status:** Proposed: confirm against developers.docusign.com before Plan 1.4
  builds on it. Design §8 asks for a doc-confirmed D-0002, and no DocuSign
  doc page is cited yet.
- **Context:** Tab and anchor positions are DocuSign 72-DPI pixels, measured
  from the top-left. PDF user space is in points with y up, and pages may
  carry `/Rotate` and a crop box offset. The pinned example PDFs have no
  rotated pages, so DocuSign's behaviour there could not be observed.
- **Sources:** `docs/superpowers/spikes/2026-11-06-spike-a-anchors.md`
  ("Coordinate frames"); controller ruling for Task 6.
- **Decision:** Anchor and tab coordinates are in the displayed (rotated)
  page frame, which is what a sender sees: origin at the top-left, y down,
  crop box offset removed, `/Rotate` applied, 1 unit = 1 point = 1 DocuSign
  pixel. Let the CropBox be (llx, lly, urx, ury) with height
  `crop_h = ury - lly`. For `/Rotate 0`, mapping from PDF user space is a
  y-flip relative to the CropBox: `x = pdf_x - llx` and
  `y_top = crop_h - (pdf_y - lly)`. For `/Rotate 90` on a CropBox of width
  `crop_w` and height `crop_h` (displayed `crop_h` wide, `crop_w` tall),
  `displayed_x = pdf_y - lly` and `displayed_y_down = pdf_x - llx`; for the
  612 x 792 test page (llx = lly = 0) this is `displayed_x = pdf_y` and
  `displayed_y_down = pdf_x`. The vertical reference point of a text run is
  the top of its glyph box: the font descriptor `/Ascent` scaled by the font
  size above the baseline, falling back to the glyph outline top when the
  descriptor has no `/Ascent`. Raw user-space values are kept for diagnostics
  only.
- **Rationale:** Consistent with a synthetic /Rotate 90 test in Spike A; a
  non-zero CropBox origin and /Rotate 180/270 are untested and are Plan 1.4
  test cases. If DocuSign uses the unrotated frame, only rotated pages are
  affected and the fix is local to Plan 1.4.

## D-0007: JWT header alg alias for RS256

- **Status:** Proposed. Built for interop with a permitted test client
  (CLEAN_ROOM: Open-source DocuSign code); confirm against
  developers.docusign.com JWT grant docs in Plan 1.2.
- **Context:** The C# SDK labels its RS256 JWT with the header
  `alg` `http://www.w3.org/2001/04/xmldsig-more#rsa-sha256` (the
  System.IdentityModel URI). The signature verified as RSASSA-PKCS1-v1_5 with
  SHA-256 against the generated key.
- **Sources:** `docs/superpowers/spikes/2026-11-06-spike-d-sdk-hosts.md`
  (Results, Findings); C# example `code-examples-csharp` commit `523695c8`
  with `DocuSign.eSign.dll` 8.5.0. The alg URI is set inside the compiled
  package (no readable source, and the example repo has no occurrence of it),
  so: observed in stub log, Spike D (`spikes/.cache/logs/stub-csharp.log`,
  `TOKEN jwt header (raw)` lines).
- **Decision:** The JWT grant accepts that URI as an alias for RS256. It
  never accepts `none`, and accepts no other algorithm.
- **Rationale:** A verifier that accepts only `RS256` rejects every C#
  client. The alias is the same algorithm, so acceptance is only slightly
  broader than DocuSign's.

## D-0008: JWT grant does not require the impersonation scope

- **Status:** Proposed. Built for interop with a permitted test client
  (CLEAN_ROOM: Open-source DocuSign code); confirm against
  developers.docusign.com JWT grant docs in Plan 1.2.
- **Context:** The Java example's eSignature API type requests the scope
  `"signature"` only (`src/main/java/com/docusign/core/model/ApiType.java:8`,
  used by `src/test/java/tests/common/JWTLoginMethodTest.java:31` in
  `code-examples-java` @ `e9aa39ed`). The same test builds its consent URL
  with `impersonation` (`JWTLoginMethodTest.java:54`). Node, Python and C#
  send `"signature impersonation"`.
- **Sources:** `docs/superpowers/spikes/2026-11-06-spike-d-sdk-hosts.md`
  (Results, Findings); Java example `code-examples-java` commit `e9aa39ed`
  with `docusign-esign-java` 6.4.0.
- **Decision:** The JWT grant does not require `impersonation` in the
  requested scope.
- **Rationale:** Requiring it would reject the Java example's JWT request.

## D-0009: Sub-project 1 key algorithms and RUSTSEC-2023-0071

- **Status:** Decided (controller ruling, Plan 1.0 final review).
- **Context:** The `rsa` crate carries RUSTSEC-2023-0071 (Marvin timing
  side channel), which affects RSA decryption and signing with private keys.
- **Sources:** `docs/superpowers/spikes/2026-11-06-spike-c-pades.md`; design
  §5.3 and §10 step 3 (revised after Plan 1.0 review).
- **Decision:** In sub-project 1, seal keys and access-token signing keys are
  ECDSA only (P-256 default, P-384 allowed). Operator-supplied RSA seal keys
  are deferred to a later plan that adopts a constant-time RSA backend. RSA
  is used only to verify RS256 JWT-grant assertions (public-key operations).
- **Rationale:** With no RSA private-key operations, `deny.toml` may ignore
  RUSTSEC-2023-0071 with that justification (Plan 1.1), and must avoid the
  `cms` "builder" RSA signing paths. Cost if wrong: operators holding
  RSA-only seal certificates wait for a later plan.
