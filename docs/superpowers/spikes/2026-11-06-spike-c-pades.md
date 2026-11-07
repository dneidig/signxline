# Spike C: PAdES B-B seal with RustCrypto, validated by pyHanko

- Date: 2026-11-06
- Plan: 1.0 (spikes), Task 4
- Code: `spikes/pades` (throwaway)
- Toolchain: rustc 1.98.0. Rust crates: `cms` **0.3.0-rc.1** (feature
  `builder`), `x509-cert` 0.3.0, `der` 0.8.3, `spki` 0.8.1, `const-oid`
  0.10.2, `p256` 0.14.0 (`ecdsa`, `pkcs8`), `sha2` 0.11.1, `rcgen` 0.14.10
  (`ring`, `pem`; no default features), `lopdf` 0.47.0, `incremental` (Spike B)
- Validator: Python 3.14.9, `pyHanko` **0.38.1**, `pyhanko-cli` **0.6.0**
  (the CLI is a separate package), which pulled `pyhanko-certvalidator` 0.33.0.
  These live in a throwaway venv at `spikes/.cache/venv` (git-ignored). No
  extras were installed (controller ruling).
- Sources: ISO 32000-2 §12.8, ETSI EN 319 142-1 (PAdES baseline), RFC 5652
  (CMS) and RFC 5035 (`signingCertificateV2`). pyHanko's MIT source was read
  only to understand its validator output and API. No iText or other
  AGPL/GPL signing code was read.

## Verdict: PASS

On `World_Wide_Corp_lorem.pdf`:

- pyHanko reports **INTACT** and **TRUSTED**, and judges the signature
  VALID.
- pyHanko's ETSI EN 319 102-1 §5.3 AdES basic validation returns
  **PASSED/OK**.
- The structure is PAdES **B-B**.

One caveat on the third point, stated plainly: **pyHanko does not print a
PAdES baseline level.** Neither `pyhanko sign validate` nor its API names
B-B, B-T, B-LT or B-LTA for a signature it validates. The `B-B` line below
comes from `spikes/pades/ades_check.py`. That script runs pyHanko's AdES
basic validation (the validation procedure for B-B signatures) through
pyHanko's API, then checks the EN 319 142-1 §6.3 B-B requirements on the
parsed signature with pyHanko's parser. Those requirements are:

- `/SubFilter /ETSI.CAdES.detached`
- the `contentType`, `messageDigest` and `signingCertificateV2` signed
  attributes
- no `signingTime` attribute
- `/M` present

It also checks that the signature has no signature time-stamp, no `/DSS` and
no document time-stamp, so it is not B-T or higher. If the controller requires
the literal string `B-B` to come from pyHanko itself, the criterion cannot be
met by any signer with pyHanko 0.38.1, and the verdict would have to read
FAIL on that point alone.

The `cms` 0.3 line worked first time with `x509-cert` 0.3, `p256` 0.14 and
`rcgen` 0.14. The 0.2.3 fallback was not needed.

## pyHanko output (verbatim)

The command was `bash spikes/pades/validate.sh out.pdf ca.pem`. The first
block is the brief's own command,
`pyhanko sign validate --pretty-print --trust ca.pem out.pdf`:

```
Name: pyHanko
Version: 0.38.1
Name: pyhanko-cli
Version: 0.6.0
Name: pyhanko-certvalidator
Version: 0.33.0
2026-11-06 21:42:16,279 - cli - WARNING - The configured trust roots are being combined with the operating system's trust list. This fallback is deprecated and will be removed in a future release, when the behaviour of '--trust-replace' becomes the default.
==============
Field 1: Seal1
==============


Signer info
-----------
Certificate subject: "Organization: signxline spike, Common Name: signxline spike seal"
Certificate SHA1 fingerprint: 7e2b79ad2523c8cceffd131ecc6bbd44e76c7fc8
Certificate SHA256 fingerprint: 623220987d6a45c4c151b02869652f8c472d516a4cd385ef6a2821615578145c
Trust anchor: "Organization: signxline spike, Common Name: signxline spike test CA"
The signer's certificate is trusted.


Integrity
---------
The signature is cryptographically sound.

The digest algorithm used was 'sha256'.
The signature mechanism used was 'sha256_ecdsa'.
The elliptic curve used for the signer's ECDSA public key was 'secp256r1' (OID: 1.2.840.10045.3.1.7).


Signing time
------------
Signing time as reported by signer: 2026-11-07T02:42:15+00:00


Modifications
-------------
The signature covers the entire file.


Bottom line
-----------
The signature is judged VALID.


--- summary line (pyhanko sign validate --trust-replace)
Seal1:623220987d6a45c4c151b02869652f8c472d516a4cd385ef6a2821615578145c:INTACT:TRUSTED,UNTOUCHED
--- AdES / PAdES level (pades/ades_check.py)
AdES basic validation (EN 319 102-1 5.3): PASSED/OK
  api status: intact=True valid=True trusted=True
  ok   SubFilter /ETSI.CAdES.detached
  ok   signed attr content_type
  ok   signed attr message_digest
  ok   signed attr signing_certificate_v2
  ok   no signed attr signing_time
  ok   /M present
  signed attrs: ['content_type', 'message_digest', 'signing_certificate_v2']
PAdES baseline level (structural, EN 319 142-1 6.3): B-B
```

Notes on this output:

- The `--pretty-print` output never prints the words `INTACT` or `TRUSTED`.
  Those come from the non-pretty one-line summary, so `validate.sh` also runs
  that.
- The one-line summary uses `--trust-replace`, which drops the OS trust store,
  so the test CA is the only anchor.
- The signing time is UTC, taken from `/M`. The local clock is UTC-5.

Output file: 72,201 bytes, `/ByteRange [0 39051 71821 380]`. The CMS blob is
1,371 DER bytes: the leaf and the CA certificate plus one ECDSA signer, inside
a 16,384-byte placeholder.

### Negative checks (that the validator is actually checking)

| Case | pyHanko summary | AdES basic validation |
|------|-----------------|------------------------|
| One byte flipped in the signed original part | `Seal1:…:INVALID` | `FAILED/HASH_FAILURE` |
| Validated against a different, freshly generated CA | `Seal1:…:INTACT:UNTRUSTED,UNTOUCHED` | (not run) |

## Seal after flatten, and other inputs

Each file was sealed with `cargo run -p pades -- seal` and checked with
pyHanko's summary line plus `ades_check.py`:

| Input | pyHanko | AdES | Level |
|-------|---------|------|-------|
| LibreOffice `libreoffice-webform.pdf` (Spike B corpus, real AcroForm), **flattened** by `incremental-cli flatten`, then sealed | `INTACT:TRUSTED,UNTOUCHED` | PASSED/OK | B-B |
| hayro `custom__annotation_checkbox.pdf`, **flattened**, then sealed | `INTACT:TRUSTED,UNTOUCHED` | PASSED/OK | B-B |
| hayro `custom__andler-optimal-lot-size.pdf` (3 pages), **flattened**, then sealed | `INTACT:TRUSTED,UNTOUCHED` | PASSED/OK | B-B |
| `World_Wide_Corp_fields.pdf`, "flattened" (no AcroForm at the pinned commit, so this is only a full rewrite), then sealed | `INTACT:TRUSTED,UNTOUCHED` | PASSED/OK | B-B |
| `libreoffice-webform.pdf` **unflattened** (seal is added to the existing `/AcroForm /Fields`) | `INTACT:TRUSTED,UNTOUCHED` | PASSED/OK | B-B |
| `lopdf-modern__node__Term_Of_Service.pdf` (xref stream and object streams, so the update writes an xref stream) | `INTACT:TRUSTED,UNTOUCHED` | PASSED/OK | B-B |

So the brief's "seal after flatten" check was done. The brief named
`World_Wide_Corp_fields.pdf` for it, but that file has no AcroForm (see
Spike B), so the real-AcroForm files Spike B flattened were used, as the
controller directed. In every case `UNTOUCHED` means pyHanko's
incremental-update diff analysis saw nothing after the signature. Flattening
happens before sealing, as a full rewrite, so it is covered by the signature.

## How `seal` works

1. **Objects, through `incremental::append_incremental`:**
   - A `/Type /Sig` dictionary with `/Filter /Adobe.PPKLite`,
     `/SubFilter /ETSI.CAdES.detached`, `/M (D:…Z)`, `/ByteRange` set to
     sentinel 10-digit integers, and `/Contents` as a hex string of
     `placeholder_bytes` zero bytes (`2 × placeholder_bytes` hex digits).
   - A merged signature field and widget: `/FT /Sig`, `/T (Seal1)`, `/V`
     pointing at the sig dict, `/Rect [0 0 0 0]` (invisible), `/F 132`
     (Print|Locked) and `/P` page 1. It is appended to page 1's `/Annots`,
     whether that array is direct or indirect.
   - `/AcroForm`: created, or extended if present (direct or indirect, and
     with direct or indirect `/Fields`), with `/SigFlags 3`.
2. **Placeholders located** only in the appended bytes:
   - `/Contents` is matched as the unique `<000…0>` run of the exact
     length.
   - `/ByteRange` is found by its first sentinel. The `[ … ]` span is then
     overwritten with `[0 a b c]`, padded with spaces to the same width, so
     no offset in the file or the xref moves.
3. **Hashing:** SHA-256 over `[0, a)` and `[b, b+c)`. The gap is the whole
   `<…>` hex string including its delimiters (ISO 32000-2 §12.8.1).
4. **CMS:**
   - Built with `cms::builder::SignedDataBuilder`, detached (`eContent`
     absent, external digest).
   - The builder adds `contentType` and `messageDigest` itself, and never
     adds `signingTime`. The spike adds `signingCertificateV2`, an
     `ESSCertIDv2` with SHA-256 as the DEFAULT (so `hashAlgorithm` is
     omitted), the certificate hash and `issuerSerial`.
   - The SignedData carries the leaf and the CA certificate.
   - The signature is ECDSA P-256 with SHA-256 (`ecdsa-with-SHA256`, a DER
     signature), from `p256::ecdsa::SigningKey`.
5. **Size check, then write:**
   - If the DER is longer than `placeholder_bytes`, `seal` returns
     `SealError::PlaceholderTooSmall { needed, have }` and no output (Review
     Focus 3).
   - Otherwise the DER is written as uppercase hex into the placeholder, and
     the rest stays `0`, which is allowed padding.

`test_ca_and_seal_key`:

- rcgen (ring backend) makes a self-signed P-256 CA (`keyCertSign`,
  `cRLSign`, `digitalSignature`, basic constraints CA) and a leaf with
  `digitalSignature` and `nonRepudiation` (rcgen calls it
  `ContentCommitment`).
- The leaf's PKCS#8 key is loaded into `p256::ecdsa::SigningKey`.
- Both certificates are valid from 2026-01-01 to 2030 (CA) or 2029 (leaf).
- They are generated per run and never written into the repo.

## RustCrypto gaps found

- **No ESS types.** Neither `cms` nor `x509-cert` has RFC 5035
  `SigningCertificateV2`/`ESSCertIDv2`. They are ~25 lines with
  `der::Sequence` derives. Plan 1.6 should own and test these.
- **`cms` 0.3 is still a release candidate** (`0.3.0-rc.1`). All its siblings
  (`x509-cert` 0.3.0, `der` 0.8, `p256` 0.14, `sha2` 0.11) are stable
  releases.
- **Builder errors lose detail.** `add_signer_info` maps every inner error
  to `der::ErrorKind::Failed`.
- **The `builder` feature pulls in a lot:**
  - `rsa` 0.10.0-rc.21, `aes`, `aes-kw`, `cbc`, `sha1`, `sha3` and
    `ansi-x963-kdf`, even for ECDSA-only signing.
  - The `rsa` crate carries the timing side-channel advisory RUSTSEC-2023-0071
    (Marvin). It is unused on this path. A `cargo deny`/audit policy should be
    decided for Plan 1.1 (`deny.toml`).
- **No PDF-signing glue.** The `/ByteRange` and `/Contents` placeholder
  handling, the field, widget and AcroForm wiring, and the PDF date for `/M`
  were all written in the spike, about 150 lines.
- **rcgen key handoff.** rcgen generates keys with ring or aws-lc-rs, not
  RustCrypto. The key crosses to `p256` through PKCS#8 DER. That is fine for a
  test CA. Production keys will come from an HSM or KMS anyway.
- **Not a gap:** the cms builder never inserts `signingTime`, so PAdES B-B
  needs no workaround there.

## Limits and notes for Plan 1.6

- Placeholder sizing: 1,371 bytes for a 2-certificate chain. Real chains
  (3–4 RSA certificates) plus a B-T time-stamp token can exceed 8 KB. Plan
  1.6 should size from the actual chain plus a TSA margin, or sign twice.
- `/ByteRange` numbers are 10 digits wide, which caps files at under 10 GB.
- Encrypted inputs are refused (inherited from Spike B).
- `/M` comes from the local system clock.
- Only page 1, an invisible widget and one signature were tested. Sealing an
  already-signed file (a second incremental signature) was **not** tested.
- The seal is B-B only. B-T (an RFC 3161 time-stamp in unsigned attributes)
  and B-LT/B-LTA (`/DSS`, document time-stamps) are out of scope.

## Reproduce

```bash
cd spikes
cargo test -p pades
cargo run -p pades -- seal .cache/code-examples-node/demo_documents/World_Wide_Corp_lorem.pdf /tmp/out.pdf /tmp/ca.pem
bash pades/validate.sh /tmp/out.pdf /tmp/ca.pem
# seal after flatten
cargo run --release -p incremental --bin incremental-cli -- flatten .cache/corpus/generated/libreoffice-webform.pdf /tmp/flat.pdf
cargo run -p pades -- seal /tmp/flat.pdf /tmp/flat-sealed.pdf /tmp/flat-ca.pem
bash pades/validate.sh /tmp/flat-sealed.pdf /tmp/flat-ca.pem
```

## Deviations from the brief

- `validate.sh` installs `pyHanko==0.38.1` and `pyhanko-cli==0.6.0` with no
  extras, following the controller ruling. It does not use the brief's
  `[pkcs11,image-support,opentype]`.
- `validate.sh` runs three commands:
  - the brief's `--pretty-print` command, verbatim;
  - the one-line summary (with `--trust-replace`), which is where
    `INTACT`/`TRUSTED` appear;
  - an extra `spikes/pades/ades_check.py`, for the AdES indication and the
    B-B level, because pyHanko does not report a level.
- The extra file `spikes/pades/ades_check.py` is not in the brief's file
  list.
