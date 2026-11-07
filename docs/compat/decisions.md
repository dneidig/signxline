# Compatibility Decisions

Behaviors not specified by public documentation, and how signxline resolves
them. Each entry: context, sources consulted, decision, rationale.

D-0003 to D-0006 are reserved by design §16 for later plans and are not yet
written: D-0003 tab default sizes, D-0004 recycle-bin semantics edge cases,
D-0005 ignored request fields, D-0006 error codes where the docs list none.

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

- **Context:** Tab and anchor positions are DocuSign 72-DPI pixels, measured
  from the top-left. PDF user space is in points with y up, and pages may
  carry `/Rotate` and a crop box offset. The pinned example PDFs have no
  rotated pages, so DocuSign's behaviour there could not be observed.
- **Sources:** `docs/superpowers/spikes/2026-11-06-spike-a-anchors.md`
  ("Coordinate frames"); controller ruling for Task 6.
- **Decision:** Anchor and tab coordinates are in the displayed (rotated)
  page frame, which is what a sender sees: origin at the top-left, y down,
  crop box offset removed, `/Rotate` applied, 1 unit = 1 point = 1 DocuSign
  pixel. Mapping from PDF user space is a y-flip:
  `y_top = page_height - pdf_y`, and for `/Rotate 90` on a 612 x 792 media
  box (displayed 792 x 612), `displayed_x = pdf_y` and
  `displayed_y_down = pdf_x`. Raw user-space values are kept for diagnostics
  only.
- **Rationale:** Spike A confirmed the mapping with a rotated-page test and
  agreement between the raw and top-left values. If DocuSign uses the
  unrotated frame, only rotated pages are affected and the fix is local to
  Plan 1.4.

## D-0007: JWT header alg alias for RS256

- **Context:** The C# SDK labels its RS256 JWT with the header
  `alg` `http://www.w3.org/2001/04/xmldsig-more#rsa-sha256` (the
  System.IdentityModel URI). The signature verified as RSASSA-PKCS1-v1_5 with
  SHA-256 against the generated key.
- **Sources:** `docs/superpowers/spikes/2026-11-06-spike-d-sdk-hosts.md`
  (Results, Findings); C# example `code-examples-csharp` commit `523695c8`
  with `DocuSign.eSign.dll` 8.5.0.
- **Decision:** The JWT grant accepts that URI as an alias for RS256. It
  never accepts `none`, and accepts no other algorithm.
- **Rationale:** A verifier that accepts only `RS256` rejects every C#
  client. The alias is the same algorithm, so acceptance is only slightly
  broader than DocuSign's.

## D-0008: JWT grant does not require the impersonation scope

- **Context:** The Java SDK sends `scope` `"signature"` only; Node, Python
  and C# send `"signature impersonation"`.
- **Sources:** `docs/superpowers/spikes/2026-11-06-spike-d-sdk-hosts.md`
  (Results, Findings); Java example `code-examples-java` commit `e9aa39ed`
  with `docusign-esign-java` 6.4.0.
- **Decision:** The JWT grant does not require `impersonation` in the
  requested scope.
- **Rationale:** Requiring it would reject the Java SDK. Accepting its absence
  is slightly broader than DocuSign's behaviour.
