# Spikes

Throwaway experiments that de-risk signxline's design before the real build
(Plan 1.0). Each spike ends with a record stating PASS or FAIL against the
criteria in its task. "Mostly works" is FAIL with notes. Nothing here ships.

| Spike | Crate | Question |
|-------|-------|----------|
| Anchors | `anchors` | Find anchor-text positions in PDFs, including rotated or scaled pages |
| Incremental | `incremental` | Incremental saves keep the original bytes as an exact prefix |
| PAdES | `pades` | Sign a PDF with a CMS blob that fits the `/Contents` placeholder |
| SDK stub | `sdkstub` | Official DocuSign SDKs can talk to a stub server (JWT `aud`, TLS) |

Each crate was added to `spikes/Cargo.toml` by its own task; the workspace
now has four members (anchors, incremental, pades, sdkstub).

## Fixtures

```bash
bash spikes/fetch-fixtures.sh
```

Clones the pinned DocuSign `code-examples-*` repositories (MIT) into
`spikes/.cache/<name>` and checks out the pinned commit. It is idempotent.
The cache is git-ignored; its files are never committed or modified.

## Running a spike

From `spikes/`, once its crate exists:

```bash
cargo test -p anchors
cargo test -p incremental
cargo test -p pades
```

The SDK stub spike runs in containers instead; see
`docs/superpowers/spikes/2026-11-06-spike-d-sdk-hosts.md` ("How to
reproduce").
