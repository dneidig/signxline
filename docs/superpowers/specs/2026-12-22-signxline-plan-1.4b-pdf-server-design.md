# Plan 1.4b — PDF engine in the server: design

- **Status:** Reviewed; the questions for the maintainer are in §18
- **Date:** 2026-12-22
- **Item:** [#6](https://github.com/occupysaas/signxline/issues/6), brief
  [`docs/paths/plan-1.4b-pdf-server.md`](../../paths/plan-1.4b-pdf-server.md)
- **Sources:** [Plan 1.4 design](2026-12-03-signxline-plan-1.4-pdf-engine-design.md)
  (§2, §3.3 to §3.5, §5 to §9, §13; "1.4 design" below);
  [sub-project 1 design](2026-11-06-signxline-sp1-core-api-design.md) §2.2,
  §2.3, §3.1, §4, §6.2, §7, §8, §13, §14 and §16 ("SP1 design");
  [breakdown §2](2026-11-06-signxline-breakdown-estimates.md), Plan 1.4;
  the [Plan 1.3 design](2026-12-18-signxline-plan-1.3-contract-envelopes-design.md)
  ("1.3 design") and the code merged up to upstream `main` at `2f6c2f4`;
  [who builds what](../../paths/design-owners.md); DocuSign's MIT-licensed
  `esignature.rest.swagger-v2.1.json` at `docusign/OpenAPI-Specifications`
  commit `858a3ae59b0edbc8beea4fa3a6d7fe803833dd68` ("the spec file"); the
  public pages listed in §16.
- **Decision IDs:** D-0003 (reserved by SP1 design §16) and D-0145 to D-0149.
- **Why a spec of its own:** the brief's "How to start" asks only for a plan
  written from the Plan 1.4 design. That design covers 1.4b only as far as
  the library's API needs it (its §13 leaves the protocol, the tab model,
  the units and the page images open), so this document designs the server
  half before the plan is written.
- **How this was written:** without the Superpowers plugin. The spec was
  written on Claude Opus 5.5 at high effort, as CONTRIBUTING §3 asks, and
  reviewed in five rounds on Claude Opus 5.5 at high effort before the plan;
  the pull request says so.

## 1. Goal

After this plan an SDK can put tabs on an envelope's PDF documents, by
position, by anchor text or from the PDF's own form fields, read them back,
and get each page's size and image. Every PDF is opened, measured and
searched in a child process that a hostile file cannot use to take the
server down.

**Done when** (the brief's, made checkable):

1. All 18 tab types of SP1 design §2.3 can be created with an envelope, with
   a recipient and through `…/recipients/{recipientId}/tabs`, and read back
   through that operation, `…/documents/{documentId}/tabs`, `GET …/recipients`
   with `include_tabs=true` and `GET /envelopes/{envelopeId}` with
   `include=recipients,tabs`. A test per type checks the round trip.
2. Anchor tabs and `transformPdfFields` place tabs on envelope create: inline
   for `status=sent`, and by the `prepare_envelope` job for a draft (§9).
3. `GET …/documents/{documentId}/pages` and
   `GET …/documents/{documentId}/pages/{pageNumber}/page_image` serve the
   pages and their images (§8).
4. A render that passes its CPU-time, memory or wall-clock limit fails that
   request with its documented error, and the server answers the next
   request. A test runs the real worker binary to each limit (§14).
5. `api/esignature.yaml` holds the seven new operations of §4, each with
   `x-source`; every response in the HTTP tests is checked against it; the
   isolation suite covers each new operation.
6. `make lint`, `make deny`, `make test`, `make test-pg`, `make test-s3` and
   `scripts/check-migrations.sh upstream/main HEAD` pass.

## 2. Non-goals

- The PDF library ([Plan 1.4a](../../paths/plan-1.4a-pdf-library.md)).
  `crates/signxline-pdf` is not changed. This plan uses its public API as
  merged (1.4 design §3.3).
- Drawing tab values, the signature and the envelope-ID stamp into the final
  document, and flattening (Plan 1.6). This plan only stores
  `envelopeIdStamping` and tries a stamp during preparation (§9.3).
- What a signer types into a tab, and the signing page that draws tabs
  (Plan 1.5). This plan validates and formats values a sender pre-fills; 1.5
  applies the same rules to typed values.
- Conversion of non-PDF documents (Plan 1.7). §9.5 says how anchors on
  converted documents are connected.
- `GET …/form_data`. [Who builds what](../../paths/design-owners.md)
  proposes it for 1.4b, but the brief does not name it. Open question 1.
- WebP page images. Open question 2. SVG (`prefer_svg`, in today's
  reference pages but not in the pinned spec file) is ignored: PNG is always
  sent, which those pages allow.
- Whether a signer without a tab may sign freeform. This plan sends an
  envelope whose signer has no tab, as 1.3 does; the public troubleshooting
  page ties `ONESIGNALLSIGN_NOT_SATISFIED` to an account setting signxline
  does not have. Plan 1.5, which builds the signing, decides.
- Tab types outside the 18, the tab operations the SP1 design does not list
  (`POST`, `PUT` and `DELETE …/documents/{documentId}/tabs`,
  `…/pages/{pageNumber}/tabs`, `tabs_blob`), deleting a page and
  `PUT …/page_image`.
- A system-call filter (seccomp) for the worker, and Windows job objects
  (§10.5). Rate limits on the page operations beyond the worker slots.

**Anti-goals** (a failure even if every test passes):

- A PDF that makes the server process crash, hang or run out of memory.
- A tab value, an anchor string, a form-field name or value, or any text or
  pixel of a document in a log line, an error message, a metric label or
  `Debug` output.
- A tab of one account readable or changeable with another account's token,
  or a page image served to a caller who may not see its envelope.
- An envelope sent with an anchor that was not found, unless the tab says
  `anchorIgnoreIfNotPresent`.
- A document accepted at send that 1.6 could not stamp or seal later
  (D-0142, 1.4 design §13).

## 3. Approaches considered

1. **A fresh child process per worker request (chosen).** The child is the
   `signxline` binary itself, started with a hidden subcommand. It sets its
   own limits before it reads a byte of the document, runs one request and
   exits. CPU time is counted per process, so a fresh process gives each
   request its own budget, and nothing a crafted file leaves behind outlives
   its request. The cost is one process start per request (a few
   milliseconds) and a copy of the document over a pipe.
2. **A pool of long-lived workers.** Cheaper per request, but `RLIMIT_CPU`
   counts the whole life of a process, the heap of one request is still
   there for the next, and a worker that was damaged by one file would serve
   the next. Rejected for this plan; it can come later behind the same
   trait if the metrics (§10.6) show the start cost matters.
3. **Threads in the server with `catch_unwind`.** Rejected by SP1 design §3.1
   and 1.4 design §3.4: stack overflow, memory exhaustion and endless loops
   cannot be caught in-process.

## 4. Operations

All under `/restapi/v2.1/accounts/{accountId}`, behind the bearer check and
`AccountGuard`, with the visibility rule of D-0130.

| Operation | `operationId` in the spec file |
|---|---|
| `GET …/envelopes/{envelopeId}/recipients/{recipientId}/tabs` | `Recipients_GetRecipientTabs` |
| `POST …/recipients/{recipientId}/tabs` | `Recipients_PostRecipientTabs` |
| `PUT …/recipients/{recipientId}/tabs` | `Recipients_PutRecipientTabs` |
| `DELETE …/recipients/{recipientId}/tabs` | `Recipients_DeleteRecipientTabs` |
| `GET …/envelopes/{envelopeId}/documents/{documentId}/tabs` | `Tabs_GetDocumentTabs` |
| `GET …/documents/{documentId}/pages` | `Pages_GetPageImages` |
| `GET …/documents/{documentId}/pages/{pageNumber}/page_image` | `Pages_GetPageImage` |

Seven operations, so 36 in all. Each is added to `api/operations.yaml` with
the public reference page it was checked against, and `make api` writes it
into `api/esignature.yaml` with its `x-source` (1.3 design §5). The plan's
first task records each reference page's address (§16 lists them) and reads
the parts not yet read, under the rule of §16; no SDK code was needed to
understand these operations.

Existing operations that change:

- `POST /envelopes`, `POST` and `PUT …/recipients`: the `tabs` of a signer are
  stored (§5), no longer ignored. `envelopeIdStamping` is stored (§9.3), no
  longer ignored; `documents[].assignTabsToRecipientId` is read (§7).
  `documents[].tabs` (the spec file's `document` definition has it) is
  refused when it is not empty, with `NOT_IMPLEMENTED_IN_THIS_RELEASE`
  naming `tabs`, by the rule of 1.3 design §8.8: tabs left out would change
  what is signed (D-0145). Tabs on a `certifiedDeliveries` recipient are an
  unknown field there (the spec file's `certifiedDelivery` has no `tabs`)
  and are ignored, as SP1 design §2.3 ignores unknown fields.
- `GET …/recipients`: `include_tabs=true` embeds each recipient's tabs.
  `include_anchor_tab_locations` and `include_metadata` are accepted and
  ignored (D-0145).
- `GET /envelopes/{envelopeId}`: `tabs` in `include`, together with
  `recipients`, embeds the tabs; alone it changes nothing, because tabs are
  answered inside their recipient (D-0145). `include_anchor_tab_locations`
  is accepted and ignored here too.
- `POST`, `PUT` and `DELETE …/recipients` on a draft: a recipient's tabs and
  anchor sources go with it, and the draft is prepared again (§9.2).
- `GET …/documents`: each document carries `pages` once it is prepared
  (pageId, sequence, width, height and dpi 72, without image bytes).
- `PUT …/documents`, `PUT …/documents/{documentId}`, `DELETE …/documents`:
  a change of a draft's documents places its anchor and transformed tabs
  again (§6.6, §7.4).
- `GET /envelopes/{envelopeId}` and `GET …/documents`: a preparation error
  of a draft is reported in `errorDetails` (§9.2).

## 5. The tab model

### 5.1 The 18 types

| List in the request | Definition in the spec file | Kind | Size from the request |
|---|---|---|---|
| `signHereTabs` | `signHere` | signature | `scaleValue` only |
| `initialHereTabs` | `initialHere` | signature | `width`, `height`, `scaleValue` |
| `dateSignedTabs` | `dateSigned` | filled at completion | `width`, `height` |
| `fullNameTabs`, `firstNameTabs`, `lastNameTabs`, `emailAddressTabs` | same names | filled from the recipient | `width`, `height` |
| `companyTabs`, `titleTabs`, `textTabs`, `emailTabs`, `numberTabs`, `numericalTabs`, `dateTabs` | `company`, `title`, `text`, `email`, `number`, `numerical`, `date` | entered by the signer | `width`, `height` |
| `noteTabs` | `note` | shown, not entered | `width`, `height` |
| `checkboxTabs` | `checkbox` | entered | `width`, `height` |
| `radioGroupTabs` | `radioGroup` with `radios` | entered | none (D-0003) |
| `listTabs` | `list` with `listItems` | entered | `width`, `height` |

The other lists of the spec file's `tabs` definition (`approveTabs`,
`envelopeIdTabs`, `formulaTabs`, `ssnTabs`, `zipTabs`, `signerAttachmentTabs`
and the rest) are refused when they are not empty, with
`NOT_IMPLEMENTED_IN_THIS_RELEASE` naming the list, as D-0005 refuses a
field whose omission would change what is signed. So is `tabGroups`.

### 5.2 Fields

The fields of SP1 design §2.3, and the type-specific ones each type needs:

- **Every type:** `tabId` (ours, a lower-case GUID, ignored on create),
  `documentId`, `pageNumber`, `xPosition`, `yPosition`, the anchor fields
  (§6), `tabLabel`, `name`, `tooltip`, `locked`, `required`, `tabOrder`,
  `recipientId` (must equal the recipient that holds the tab, else the item
  fails with `INVALID_REQUEST_PARAMETER`).
- **Size:** `width`, `height`, `scaleValue`, as §5.1 says per type.
- **Text-like types:** `value`, `font`, `fontSize`, `bold`, `maxLength`.
- `signHere`, `initialHere`: `optional`.
- `checkbox`: `selected`. `radioGroup`: `groupName`, `radios`, each with
  `value`, `selected`, its own position or anchor fields, `locked` and
  `required`. `list`: `listItems` (`text`, `value`, `selected`).
- `numerical`: `numericalValue`, `minNumericalValue`, `maxNumericalValue`,
  `validationType`, `localePolicy` (§5.5).

Fields that change only how a tab looks or is navigated (`italic`,
`underline`, `fontColor`, `caption`, `disableAutoSize`, `templateLocked`,
`templateRequired`, the `…Metadata` objects, `anchorTabProcessorVersion`,
`source`, `status`) are accepted and ignored. Fields that would change what
is signed or who may fill a tab are refused when their value asks for
something, with `NOT_IMPLEMENTED_IN_THIS_RELEASE` naming the field, by the
rule of 1.3 design §8.8: `conditionalParentLabel`, `conditionalParentValue`,
`shared`, `requireAll`, `requireInitialOnSharedChange`,
`shareToRecipients`, `concealValueOnDocument`, `validationPattern`,
`validationMessage`, `tabGroupLabels`, `customTabId`, `mergeField`,
`formula`, `handDrawRequired`, `isSealSignTab`, `stampType` other than
`signature`, `anchorTabScope`. D-0145 lists them; the matrix gets a row.

### 5.3 Checks

All numbers may be sent as JSON numbers or strings, as 1.3 accepts them.
Each failure is `INVALID_REQUEST_PARAMETER` on its item, with the path of
the field in the message, unless a code is named.

- `pageNumber`, `xPosition`, `yPosition`: integers, `pageNumber` at least 1,
  positions at least 0 (the spec file: "Must be an integer. May be zero";
  the public `tabs/fixed/` page: negative positions are an error).
  A tab has either `anchorString` or `documentId` with `pageNumber` and both
  positions; with neither, the item fails. With both, the anchor wins and
  the position fields are ignored (D-0145).
- `documentId` must name a document of the envelope
  (`DOCUMENT_DOES_NOT_EXIST`). Once the document is prepared, the page must
  exist and the tab's top-left corner must lie on the page, in the
  displayed frame (1.4 design §5). Before that, the check runs in
  preparation (§9).
- `width`, `height`: integers from 1 to 10,000. `scaleValue`: a number from
  0.5 to 2.0 (the spec file).
- `tabLabel`: at most 500 characters (the spec file). `value`: at most 4000
  bytes (the spec file, `text`). `listItems` and `radios`: at most 1000
  each; at most one selected.
- `fontSize`: one of the spec file's `Size7` to `Size72`; `font`: one of its
  list. Both are stored for 1.6 and do not change the size except through
  D-0003.
- `value` by type: `numberTabs` a decimal number (optional `-`, digits,
  optional `.` and digits); `emailTabs` the address shape 1.3 checks;
  `numericalTabs` §5.5. On `signHereTabs`, `initialHereTabs`,
  `dateSignedTabs`, `fullNameTabs`, `firstNameTabs`, `lastNameTabs`,
  `emailAddressTabs`, `companyTabs` and `titleTabs` a sent `value` is
  ignored: the index page of EnvelopeRecipientTabs
  (`…/reference/envelopes/enveloperecipienttabs/`) marks the values of all
  nine as ones that cannot be set; the signer and completion fill them.
  That page contradicts itself on `listTabs`: its table of tab types says the
  value can be set, its table of properties says it cannot. signxline
  lets a sender pre-select a list item (`listItems[].selected`), as the
  spec file's `listItem` allows, and records the reading in D-0145.
- `locked=true` with an empty `value` on a type the signer fills is allowed;
  1.5 decides how it shows.
- **Who may hold tabs:** signers only (the public index page of the
  EnvelopeRecipientTabs group, `…/reference/envelopes/enveloperecipienttabs/`,
  says tabs apply to signers and in-person signers, and 1.3 refuses
  in-person signers). Non-empty tabs on a carbon copy fail
  that recipient with `INVALID_REQUEST_PARAMETER` (D-0145); on a certified
  delivery they are ignored (§4).
- **Limits** (D-0145): at most 1000 tab items in one request (D-0006), and
  at most 10,000 tabs in an envelope, counting every anchor match, radio and
  transformed field. One more is `INVALID_REQUEST_PARAMETER`, on the call or,
  in preparation, on the document that would add it.

### 5.4 Sizes and units

Positions and sizes are stored and answered as integer pixels of 1/72 inch,
which are PDF points in the displayed page frame (D-0002, D-0140). Values
computed from an anchor or a form field are rounded once, half away from
zero, at the end. A size not sent comes from D-0003:

| Types | Default width × height (pixels) |
|---|---|
| `signHere` | 140 × 40, times `scaleValue` |
| `initialHere` | 56 × 40, times `scaleValue` (sent `width`/`height` are scaled too) |
| single-line text types, `list` | 120 × line height |
| `note` | 200 × 3 line heights |
| `checkbox`, each radio | 12 × 12 |

The line height is `ceil(1.5 × fontSize)`, with `fontSize` 11 when none is
sent, so 17 pixels by default. A transformed field keeps the size of its
widget (§7). The public pages read for this plan give no default sizes
(§16), so all of these are D-0003's.

### 5.5 `numericalTabs` and `localePolicy`

The public number-fields page (`…/concepts/tabs/number-fields/`, read
2026-12-21) and the spec file give these rules:

- `numericalValue` is a decimal with at most two fraction digits (the page:
  no supported format has more), between `minNumericalValue` and
  `maxNumericalValue`, whose defaults and outer bounds are -999999999.99 and
  999999999.99 (the page and the spec file). A value outside, or a bound
  outside those, is `INVALID_REQUEST_PARAMETER` on the tab.
- **How `numericalValue` is written** (D-0145). The page's request example
  sends it plain (`20000`) and its stored example holds thousands separators
  (`-50,000.00`); it does not say what input is accepted. signxline accepts
  an optional `-`, digits either plain or in comma-separated groups of
  three, and an optional `.` with one or two digits; anything else is
  `INVALID_REQUEST_PARAMETER`. It answers the value as the page's stored
  example shows it: comma thousands separators and two decimals
  (`-50,000.00`), whatever the locale.
- `validationType` is `number` or `currency` (any case), default `number`.
- `value` is computed from `numericalValue` and answered; a sent `value` is
  ignored.
- **Formats.** The names the spec file lists for `currencyPositiveFormat`
  and `currencyNegativeFormat` spell their layout (`CSym`, `Space`, the
  thousands and decimal separators `Comma`, `Period`, `Space`, `Quote`,
  `Minus`, `OPar`/`CPar`, `Leading`); each listed name is implemented as it
  spells. A positive and a negative format that use different thousands or
  decimal separators are `INVALID_REQUEST_PARAMETER` on the tab, as the page
  says such a pair is an error, also when one of them comes from the
  culture. A `number` value uses the separators and the sign style of the
  formats in force, without the symbol: the page's number example with an
  explicit negative format in parentheses is `(50.000,00)`.
- **Culture defaults** (D-0145), for `Default` or a missing format:

  | `cultureName` | Currency, positive and negative | Number | Currency |
  |---|---|---|---|
  | `en`, or none | `$1,234,567.89`, `($1,234,567.89)` | `1,234,567.89`, `(1,234,567.89)` | `USD` |
  | `fr` | `1 234 567.89 €`, `-1 234 567.89 €` | `1 234 567.89`, `-1 234 567.89` | `EUR` |
  | any other | as `en` | as `en` | `USD` |

  The `fr` row is the page's example for that culture. The `en` row is
  ours, built from the page's default U.S. stored value `($50,000.00) USD`
  (with `useLongCurrencyFormat`) and the spec file's example `($ 1,234.56)`;
  the two differ in the space after the symbol, and the row follows the
  page. The page says that without a policy the sender's own locale policy
  applies; signxline
  has no user settings, so `en` stands in for it, and every other culture
  falls back to `en` too. Both are differences, in the matrix.
- **Currency symbol** from `currencyCode` (any case): `USD` `$`, `EUR` `€`,
  `GBP` `£`, `JPY` `¥`; any other code of the spec file's list is written as
  its three letters in the symbol's place; a code not in that list is
  `INVALID_REQUEST_PARAMETER`.
- `useLongCurrencyFormat=true` appends a space and the three-letter code,
  as the page's example `($50,000.00) USD` shows.
- The rules and both tables live in `signxline-core`, so 1.5 applies the
  same ones to what a signer types, and each row has a unit test.

### 5.6 Reading tabs back

`EnvelopeRecipientTabs` and `EnvelopeDocumentTabs` group tabs by list, as
the spec file defines them. Each tab carries `tabId`, `recipientId`,
`recipientIdGuid`, `documentId`, `pageNumber`, `xPosition`, `yPosition`,
`width`, `height`, `tabType`, `tabLabel` (the type's name when none was
sent, as the spec file says), `status` `active`, the stored fields, and its
anchor fields when it came from an anchor. Numbers are strings, as in 1.3.
An anchor tab that is not placed yet (a draft before its preparation) is
answered once, with its anchor fields and without `documentId`,
`pageNumber` or a position. `GET …/documents/{documentId}/tabs` takes
`page_numbers` (a comma list of page numbers; anything else is
`INVALID_REQUEST_PARAMETER`) and ignores `include_metadata`.

### 5.7 Changing tabs

- **When:** on a draft not in the recycle bin, always; on a `sent` or
  `delivered` envelope, only the tabs of a recipient who is still `created`
  (routing has not reached them). The reference page of
  `Recipients_PutRecipientTabs` (first part, read 2026-12-21) makes an update
  of a tab whose recipient is not `created` an error and sends changes after
  the send through a correction flow signxline does not have, and SP1 design
  §6.1 allows after the send only "the operations the docs allow". So a
  recipient who is `sent` or later cannot get tab changes, although D-0133
  lets such a recipient itself still change; the same rule holds for `POST`
  and `DELETE` (D-0145). Otherwise `ENVELOPE_INVALID_STATUS`: for the whole
  call when the envelope's state is the cause, on the item when the
  recipient's is.
- **Answers:** `POST` `201`, `PUT` and `DELETE` `200`, each with the tabs of
  the request and an `errorDetails` on each failed item (the reference
  pages, D-0006).
- **`POST`** adds tabs, with the checks of §5.3. On a draft, anchors are
  placed by the next preparation. After the send the documents are fixed,
  so anchors are placed inline, in the request, with the worker (§9.4).
- **`PUT`** changes tabs named by `tabId` in the list of their type. A
  `tabId` the recipient does not hold, or one sent in the list of another
  type, is `TAB_DOES_NOT_EXIST` on the item (signxline's own code, D-0149).
  It may change every field of §5.2 except the anchor fields, `tabId` and
  `recipientId` (the reference page: some anchor fields may be set in a
  `POST` only). A `value` on a type whose value cannot be set (§5.3) is
  ignored, as the page marks those values. The position of a tab placed by an anchor or a form field
  may change; it then counts as a fixed tab (§6.6).
- **Transformed tabs** on a draft may be changed and deleted like others,
  and such a change clears no mark (§9.2). It lasts until something remakes
  the transformed tabs: a change of the documents, of a tab that did not
  come from a transform, or of the recipients (§9.2's table). Then the
  caller's changes to them are lost and they get new `tabId`s (D-0147).
- **`DELETE`** deletes the tabs named by `tabId`; an unknown one is
  `TAB_DOES_NOT_EXIST` on the item. Deleting a radio deletes that radio;
  deleting the group deletes all its radios.
- Every change appends one audit event in its transaction, naming tabs by
  `tabId` and type only, never by label or value (1.3 design §8.6), and is a
  compare-and-set on the envelope's version (D-0137). Multi-item rules are
  D-0006's.

## 6. Anchor tabs

### 6.1 Fields

`anchorString`, `anchorXOffset`, `anchorYOffset`, `anchorUnits`,
`anchorIgnoreIfNotPresent`, `anchorCaseSensitive`, `anchorMatchWholeWord`,
`anchorAllowWhiteSpaceInCharacters` and `anchorHorizontalAlignment`. The
last two are not in SP1 design §2.3; the library supports both and the
spec file documents both, so the API accepts them (1.4 design §13, D-0146).

### 6.2 Search

- One `find_anchors` call per document, with all distinct queries of the
  envelope that are not yet placed (1.4 design §13). A query is the
  anchor string with its three matching flags; two tabs with the same query
  share its matches.
- Every document of the envelope is searched, in document order, and every
  match places a tab, as the public auto-place page says ("every instance").
  A `documentId` sent with an anchor tab does not limit the search
  (D-0146).
- Defaults, as the spec file and D-0141 give them: case-insensitive, not
  whole-word, extra whitespace allowed.

### 6.3 Position

With `first` and `last` the boxes of the match's first and last glyph (1.4
design §6.4), all in points of the displayed frame:

- `anchorHorizontalAlignment` `left` (default): x = `first.x` + x offset.
  `right`: x = `last.x + last.width` + x offset, the right edge of the
  anchor. The spec file says the tab's left side is aligned "with the last
  character"; the public auto-place page says the offset is measured from
  the anchor's right edge. This plan takes the right edge and logs the
  reading in D-0146.
- y = `first.y` (the top of the anchor, D-0140) + y offset.
- Offsets are decimal numbers, negative allowed, in `anchorUnits`:
  `pixels` (default) and `points` 1, `inches` 72, `mms` 72/25.4, `cms`
  720/25.4 per unit. `points` is in SP1 design §8 but not in the spec
  file's list; it is accepted as a synonym of `pixels`, because both are
  1/72 inch (D-0146). Any other unit is `INVALID_REQUEST_PARAMETER`.
- The result is rounded (§5.4). A tab whose top-left corner falls outside
  its page fails, as a fixed tab would (D-0146).

### 6.4 Not found

- A query with no match in any document: the envelope's preparation fails
  with `ANCHOR_STRING_NOT_FOUND`, naming the first document, unless every
  tab with that query has `anchorIgnoreIfNotPresent=true`; those tabs are
  then dropped and not answered in reads. The public auto-place page says
  that an error is returned and names no code, and the public error pages
  list none for it, so the code is signxline's own (D-0149, open question
  4).
- A document whose text cannot be searched (the search hits a limit of 1.4
  design §3.5 or of the worker, or fails inside the library) fails with
  `ANCHOR_TAG_PROCESSING_FAILURE`, which the public troubleshooting page
  documents for text that cannot be extracted for anchors.

### 6.5 Limits (D-0146)

The cost of a query is at worst the length of the text times the length of
the anchor (1.4 design §13). The public pages give no limits. So:

- an `anchorString` has at most 200 characters after trimming, and may not
  be empty;
- an envelope has at most 100 distinct queries;
- one anchor tab places at most 1000 tabs.

The first two are checked on the request (`INVALID_REQUEST_PARAMETER` on the
item), the third in preparation (on the document where the 1001st match
falls). The worker's CPU and wall-clock limits bound the rest.

### 6.6 Anchors on a draft whose documents change

An anchor tab as sent is kept as its *source*. Preparation places each
source that has not been placed: the first match keeps the source's
`tabId`, each further match is a new tab with its own `tabId`. These tabs
are ordinary tabs from then on.

When a draft's documents change (a document added, replaced or deleted),
every tab placed by an anchor is deleted and every source whose tabs were
not all deleted by the caller becomes unplaced again, so that the next
preparation searches the new documents. Changes made to the second and
later matches since the last preparation are lost, and they get new
`tabId`s. Once the envelope is sent, documents cannot change, and placed
tabs are never moved again. D-0146 records this.

## 7. `transformPdfFields`

### 7.1 When

For each document with `transformPdfFields=true` (stored per document from
now on; 1.3's envelope-level flag, set when any document asks, stays as it
is), preparation reads its form fields with `form_fields`. Tabs are made
from them (§7.2, §7.3). Then, if the document has fields,
`remove_form_fields` writes the working copy, which is stored in the
document's `working_blob_id` (the `pdf_blob` of SP1 design §4) and used from
then on for page images, anchors and 1.6. The original bytes stay as they
are, for the archive.

SP1 design §7 asks to "normalise to a working copy" every PDF. This plan
writes one only for a transformed document: for every other document the
original is the working copy, because nothing in 1.4b changes it, and the
stamp check (§9.3) has already shown that 1.6 can rewrite it (D-0147).

- `has_signatures` is asked first. A signed document with
  `transformPdfFields=true` fails with `UNABLE_TO_LOAD_DOCUMENT`: removing
  the fields deletes their signatures (D-0144), and the public
  troubleshooting page uses that code for processing that would break an
  existing signature (D-0147).
- `CannotRewrite` from `remove_form_fields` fails the document with
  `PDF_VALIDATION_FAILED`. The file opened, but it cannot be rewritten, and
  1.6 would fail on it after everyone signed (D-0142, 1.4 design §13).
- Without `transformPdfFields`, form fields stay in the document and are
  drawn in page images; they are not tabs.

### 7.2 Which tab type

The public pdf-transform page (read again 2026-12-21) chooses the type by
the field's name alone. A name that contains, anywhere, one of its fragments
directly after `Docusign` or `eSign` gives that type. The page writes the
prefix `Docusign` (older material writes `DocuSign`) and does not say
whether case counts, so the prefix and the fragment are compared without
regard to ASCII case (D-0147). The longest fragment wins, so
`SignHereOptional` beats `SignHere`:

| Fragment | Tab |
|---|---|
| `SignHere`, `SignHereOptional` | `signHere`, the second with `optional=true` |
| `InitialHere`, `InitialHereOptional` | `initialHere`, likewise |
| `DateSigned`, `FullName`, `FirstName`, `LastName`, `EmailAddress`, `Company`, `Title`, `Number`, `Date`, `Note`, `List`, `Checkbox`, `Radio` | that type |
| `IgnoreTransform` | no tab; the field is still removed |
| `EnvelopeID`, `SSN`, `ZIP5`, `ZIP5DASH4`, `Approve`, `Decline`, `View`, `SignerAttachment`, `SignerAttachmentOptional` | refused: the document fails with `NOT_IMPLEMENTED_IN_THIS_RELEASE` naming the tab type, not the field (D-0147) |

A field without a fragment becomes a data field, a `text` tab, whatever its
kind, as the page says: a check box, a radio button, a choice or an
unsigned signature field included. Its `value` is the field's value as the
library reads it (a check box's on-state when checked, else empty; a
multi-select joined with newlines). `PushButton` and hidden fields make no
tab, because they carry nothing to fill. The fragment decides the type even
when the field's kind does not fit it (`Checkbox` on a text field gives a
`checkbox` tab, unchecked unless the value is the on-state). Mapping by kind
would be more useful for check boxes, but it is not what the page
describes; open question 5 asks the maintainer, and choosing it would add a
matrix row ("transformPdfFields: fields without a fragment map by their PDF
kind").

A radio button with the `Radio` fragment: the buttons that share a field
name make one `radioGroup`, named by the field, each button a radio whose
`value` is its on-state. A `List` field: a `list` whose `listItems` are the
choice's options.

### 7.3 Properties and recipient

- The public page maps name to `tabLabel`, tooltip to `name`, read-only to
  `locked`, required to `required`, default value to `value` and maximum
  length to `maxLength`. The field's current value, when it has one, is the
  `value` instead (the page says the tab keeps the field's value); a check
  box or radio sets `selected`. The position and size are the widget's
  bounds, rounded (§5.4). A widget without a name gets the type's name as
  `tabLabel`.
- **A field whose name equals the `tabLabel` of a tab the sender gave**
  (case-sensitive, as the spec file's `transformPdfFields` and the public
  page say) makes no tab of its own: its value becomes that tab's `value`
  when the sender left the value empty.
- **Every other tab goes to one recipient:** the document's
  `assignTabsToRecipientId` (public pdf-transform page), else recipient `1`.
  That recipient must be a signer of the envelope; if `1` does not exist or
  is not a signer, the first signer by routing order and then
  `recipientId` (SP1 design §7, "the first signer"). An
  `assignTabsToRecipientId` that names no signer fails the document with
  `INVALID_REQUEST_PARAMETER`. D-0147 records how the two sources were
  combined.
- Transformed tabs count toward the 10,000 of §5.3 and are checked like
  sent ones (a value that is not a number on a `number` tab fails the
  document).

### 7.4 On a draft whose documents change

Replacing or deleting a document deletes the tabs made from its fields and
its working copy; a replacement is transformed again by the next
preparation. A transformed tab the caller changed is replaced too.

### 7.5 On a draft whose recipients change

Who gets the transformed tabs depends on the recipients (§7.3). So on a
draft with a transformed document, adding or deleting a recipient, or
changing a recipient's `routingOrder` (which can change "the first signer";
1.3 refuses a change of a recipient's type), marks every transformed
document unprepared:
its transformed tabs and working copy are deleted, and the next preparation
makes them again from the original. Deleting the recipient who held them
deletes them at once, with its other tabs. After the send, a recipient's
transformed tabs stay with it, and deleting it deletes them (D-0133 allows
it only before the recipient acts). D-0147 records this.

## 8. Pages and page images

### 8.1 `GET …/pages/{pageNumber}/page_image`

- **Format:** PNG only (`image/png`, the only type the spec file lists for
  this operation), with `X-Content-Type-Options: nosniff` and
  `Cache-Control: private, no-store`. WebP is open question 2.
- **Size:** `dpi` is an integer from 1 to 310, default 94. The spec file and
  the public reference page document that range and default for
  `Pages_GetPageImages` only; the reference page of `Pages_GetPageImage`
  gives neither, so this operation takes the same (D-0148). The
  scale is `dpi / 72` pixels per point. `max_width` and `max_height`
  (integers of at least 1) lower the scale until the image fits, which the
  spec file describes as recalculating the dpi. The result is then lowered
  further, if needed, to the library's limit (8192 pixels a side, 32 million
  pixels, 1.4 design §7), so a giant page gives a smaller image instead of
  an error. The library gets `RenderSize::Scale`, or `RenderSize::Width` for
  the three widths below.
- **The three widths** of SP1 design §7 (480, 960, 1600) are what the signing
  app (1.5) asks for: `max_width` of exactly one of them with no `dpi` or
  `max_height` renders at that width.
- `show_changes` and `prefer_svg` are accepted and ignored.
- **Pixels:** opaque RGB, 8 bits a channel (1.4 design §7: the render is
  opaque), so a PNG is at most about 3 bytes a pixel.
- **Errors:** a page that does not exist is `PAGE_IMAGE_NOT_FOUND` (public
  troubleshooting page); so is a render that fails or passes a worker limit.
  A parameter out of range is `INVALID_REQUEST_PARAMETER`. A document that
  is not a PDF yet (1.7) is `PAGE_IMAGE_NOT_FOUND` too.
- The image is of the working copy when there is one (§7.1), else of the
  original. It shows what the file draws, annotations included (1.4 design
  §7), and no tabs.

### 8.2 `GET …/pages`

Returns `pageImages`: `pages` of the window, with `startPosition`,
`endPosition`, `resultSetSize`, `totalSetSize` and `nextUri` or
`previousUri` as the list operations of 1.3 page. Each page is a `page`:
`pageId` (a GUID of ours, stable for the document's life), `sequence` (the
page number), `width` and `height` (pixels of the image sent), `dpi` (the
effective one: `dpi / 72` times every lowering below, rounded down, at
least 1), `mimeType` `image/png` and `imageBytes`, the base64 PNG of the
page at that size. It is the image `page_image` returns for the same
parameters unless the lowering of this operation (below) made it smaller.

- **`imageBytes`.** The spec file and the public reference page describe it
  only as "the number of image bytes", while the operation "returns images".
  This plan carries the image, as the operation's purpose says (D-0148,
  open question 8).
- **Window.** `count` defaults to 10 and may be at most 10;
  `start_position` is a page index from 0. `start_position=thumbnail` (the
  reference page offers it without saying what it returns) is
  `INVALID_REQUEST_PARAMETER` (D-0148). `nocache` is ignored, as the cache
  is never stale (§8.3).
- **Bytes of one answer** (D-0148). In this operation each image is lowered
  further, to at most 1600 pixels wide and 4 million pixels, so one PNG is
  at most about 12 MiB, and the worker's frame for it is capped at 16 MiB
  (§10.2). The images of one answer together hold at most 16 MiB before
  base64: the window ends at the page that would pass that, `endPosition`
  and `nextUri` say where to go on, and the first page of a window is always
  sent. So one answer holds at most about 22 MiB of base64 plus the JSON
  around it, and the server holds one such answer per request it serves.
  The window is rendered in one worker request, which renders page by page
  and stops when the parent's byte count is reached.

### 8.3 Cache

Images are stored as blobs of the envelope's account (encrypted, Plan 1.1),
with a `page_image` row, only for the three widths of §8.1 and the default
(`dpi` 94 with no maximum). Others are rendered each time.

- **Key:** the blob that was rendered (the working copy, or the original
  when there is none), the page and the width in pixels. A lookup uses the
  document's current blob, so a working copy that preparation writes (§7.1)
  makes every image of the original unreachable at once, and no read can
  meet a stale image.
- **Writes:** after the render, in a transaction that inserts the row only
  if the rendered blob is still the document's current one
  (`INSERT … SELECT … WHERE EXISTS`, `ON CONFLICT DO NOTHING`). A render
  that raced a preparation or a document change, or lost a race with the
  same render, inserts nothing and deletes its own object.
- **Clean-up:** rows reference their rendered blob; when a working copy or
  a replaced document's blob is deleted, its rows go with it (`ON DELETE
  CASCADE`) and their objects are deleted after the commit, best effort; the
  sweep of 1.3 design §8.3 catches the rest. Preparation that writes a
  working copy deletes the rows of the original in its transaction. The
  purge of a draft deletes them with the envelope.
- A cached image is served without starting the worker.

### 8.4 Access and slots

The caller must see the envelope (D-0130). Page operations work in every
state, a draft before preparation included: then the worker opens the
document for the request. Page requests use their own worker slots
(`image_workers`, §10.4), never those of preparation, so no caller can
starve a send by asking for images. A page request that waits longer than
its wall-clock limit for a slot answers `503` with `Retry-After: 5` and no
body (D-0148).

## 9. Preparation

### 9.1 What it does

1.3's `Preparer` hook (1.3 design §8.4) is replaced by a preparer that uses
the render worker. For an envelope it:

1. fails at once with the stored error if the envelope carries the
   migration's block (§9.2, "Envelopes from before this plan"); otherwise
   finds the documents that are not prepared (their mark is cleared, §9.2,
   or, on a draft only, was set by another build of the server) and the
   anchor sources that are not placed;
2. runs one worker request per document that needs one (§10.2), with the
   calls it needs: open (page sizes), `has_signatures`, for
   `transformPdfFields` `form_fields` and `remove_form_fields`, for
   unplaced anchors `find_anchors`, and the stamp check (§9.3);
3. computes, in `signxline-core`, the anchor tabs (§6), the transformed tabs
   (§7) and the check of every fixed tab against the page sizes;
4. writes, in one transaction with a compare-and-set on the envelope's
   version: the pages, the working copies, the placed and transformed tabs,
   the documents' prepared mark with the server's build ID (§9.2), the
   cleared `preparation_error` and one audit event (`documents prepared`,
   naming document IDs only).

The first error stops it: `(code, documentId)`, as 1.3's hook returns.

### 9.2 When

- **`status=sent`** on create, and every send of a draft: inline, before the
  send's commit, within `api.send_budget_secs` (1.3, unchanged). A failure
  commits nothing (create) or leaves the draft a draft (send). SP1 design
  §6.2 says a send always runs preparation again. Here the send runs it
  again for everything whose result could have changed since the last
  preparation, and reuses the rest: the marks are cleared by every change
  that could change a result (the table below), a mark holds the build ID of
  the server that set it and, on a draft, counts only for the same build (a
  new build of the library can change results), and preparation is
  deterministic, so running it again would give the same result (D-0149).
  The build ID is the SHA-256 of the running executable
  (`CARGO_PKG_VERSION` is the same for every build between two releases),
  computed once at start in `apps/signxline` with `sha2` and passed into
  `ApiState`; the in-process test `Renderer` runs inside a test binary, so
  tests pass an ID of their own. On Linux the bytes are read through
  `/proc/self/exe`, which is the running file even after an upgrade
  replaced it on disk. On macOS `current_exe()` gives a path, which after an
  upgrade may hold the new binary, so the ID can name a build that is not
  the one running; the matrix notes it. If the read fails, `serve` refuses
  to start. After the send, a mark of any build counts as prepared (§9.4).
- **A draft:** a `prepare_envelope` job is enqueued in the transaction of the
  create and of every change of its documents, tabs or recipients, with the
  dedupe key
  `prepare:<envelopeId>:<version>`. The job prepares at that version; when
  its compare-and-set loses, a newer job exists and it ends. A failure is
  stored as the envelope's `preparation_error` (code and `documentId`), and
  `GET` answers it in the envelope's and that document's `errorDetails`
  (SP1 design §6.2). The next change clears it. A job error that is not the
  document's (the store, a worker that cannot start) is retried by the
  queue, not stored.
- Reads never wait for preparation: they answer what is stored.
- **What a change clears.** This is the one place that says it; §6.6, §7.4
  and §7.5 describe the consequences.

  A change clears the union of what every row it matches clears.

  | Change on a draft | Clears |
  |---|---|
  | A document added, replaced or deleted (its bytes, `transformPdfFields` or `assignTabsToRecipientId` included) | that document's mark, its pages, working copy and transformed tabs; every anchor placement of the envelope (§6.6) |
  | A tab that did not come from a transform (fixed or anchor) added or deleted, or its `tabLabel` or `value` changed, on an envelope with a document that has `transformPdfFields` | the mark of every such document, because `tabLabel` matching (§7.3) gives field values to sender tabs: its transformed tabs are made again, edits to them are lost and they get new `tabId`s (D-0147) |
  | A transformed tab changed or deleted by the caller | nothing: the change stands until a row above or below remakes the transformed tabs |
  | An anchor tab added | also its own source, which is pending |
  | A fixed tab added or moved | nothing more; it is checked against the stored pages at once, or by the next preparation if its document has none |
  | A recipient added or deleted, or its `routingOrder` changed | the mark of every document with `transformPdfFields` (§7.5) |
  | Anything else (subject, custom fields, a tab's other fields) | nothing |

  After the send, documents cannot change and only §9.4 runs.
- **Envelopes from before this plan** (D-0149): the migration marks no
  document prepared and enqueues no job. A draft is prepared by the job of
  its next change, or at its send. A sent envelope stays as it is: its tabs
  were ignored by 1.3, so it has none; `GET …/documents` answers no `pages`
  for it; page images work, as they open the document per request; a
  `POST` of tabs to it runs `open` on each document without pages, inline,
  and stores only the pages (§9.4).
  1.3 stored `transformPdfFields` per envelope only (set when any document
  asked), so which documents asked is lost: the migration sets the new
  per-document flag to false everywhere, and gives each draft whose
  envelope flag is set the `preparation_error` `INVALID_REQUEST_PARAMETER`
  on its first document and the block `preparation_blocked`, so that the sender sends its documents again with
  the flag where it belongs, rather than having some forms silently not
  transformed or others transformed without asking. A sent envelope with
  the flag keeps its forms as they are; the matrix says so. While the block
  is set, preparation fails at once with that error (§9.1 step 1), so a
  send fails with it and no other edit clears it; a change of the draft's
  documents clears the block, and the next preparation then runs.

### 9.3 The stamp check and `envelopeIdStamping`

Every document's working copy is stamped once in the worker with a fixed
test text of the stamp's length, and the result is thrown away. A
`CannotRewrite` or `UnsupportedText` fails the document with
`PDF_VALIDATION_FAILED`, so the failure comes at send and not after everyone
has signed (D-0142, 1.4 design §13). `envelopeIdStamping` is stored on the
envelope for 1.6; the check runs whether or not it is set, because 1.6
rewrites every document when it flattens.

### 9.4 Anchors after the send

A `POST …/recipients/{recipientId}/tabs` on a sent envelope runs, inline, in
the preparation slots, under `api.send_budget_secs`, only this:

- `open` on each document the new tabs need (a fixed tab's document, or
  every document for an anchor) that has no pages at all (sent before this
  plan), to store its pages;
- `find_anchors` for the new anchors, on the stored working copy or
  original;
- the check of every new fixed tab against the pages, as on a draft.

It writes only those pages and the new placed tabs, with an audit event. A
document's mark counts whatever build set it; no transform, stamp check or
rewrite runs, no working copy is written and no transformed tab is made or
remade, so §6.6 holds. A failure fails that item (`ANCHOR_STRING_NOT_FOUND`
or `ANCHOR_TAG_PROCESSING_FAILURE`); the others commit (D-0006).

### 9.5 Converted documents

[Who builds what](../../paths/design-owners.md#proposed-owners) gives
anchors on converted documents to whichever of 1.4b and 1.7 merges second.
If 1.7 has merged first, this plan runs preparation on the converted PDF and
adds the test of an anchor in an HTML and a Word document (scenario 2).
Otherwise 1.7 does.

### 9.6 Tabs in Connect payloads

[Who builds what](../../paths/design-owners.md) gives tabs in Connect
payloads to whichever of 1.4b and 1.7 merges second. If 1.7 has merged
first, this plan adds the tabs of each recipient to the payloads 1.7 sends
when the configuration asks for them, with a test. Otherwise 1.7 does.

## 10. The render worker

### 10.1 Process

- **Child:** `signxline render-worker`, a hidden subcommand that reads no
  configuration file and opens no store. Before it reads its request it:
  sets a panic hook that prints nothing (1.4 design §3.4); on Linux, asks to
  be killed when its parent dies (`PR_SET_PDEATHSIG`), then checks that
  `getppid()` is still the process ID the parent passed as an argument and
  exits at once if not (the parent died before the `prctl`), and sets
  `PR_SET_NO_NEW_PRIVS`; sets its resource limits, soft and hard alike so
  they cannot be raised: `RLIMIT_AS` (memory), `RLIMIT_CPU` (CPU time,
  hard one second above soft), `RLIMIT_FSIZE` 0 (it writes no file),
  `RLIMIT_CORE` 0 and `RLIMIT_NOFILE` 16. The limits come as arguments
  from the parent. It starts no threads and runs no async runtime.
- **Parent:** a `RenderPool` in `apps/signxline` implements the
  `signxline-api` trait `Renderer` (§11). `PR_SET_PDEATHSIG` fires when the
  *thread* that started the child ends, and tokio's blocking threads end
  when idle. So every child is started by one dedicated spawner thread that
  lives as long as the process; the async side asks it over a channel and
  gets the child back. `kill_on_drop` and the async pipes need tokio's
  `Command`, which must be spawned inside a runtime, so the spawner thread
  holds the runtime's `Handle` and enters it (`Handle::enter`) while it
  spawns. Each request takes a slot, starts
  the child with `std::env::current_exe()`, an empty environment, the
  working directory `/`, stdin and stdout as pipes, stderr to `/dev/null`
  (a dependency's message could quote the document) and `kill_on_drop`.
  It writes the request, closes stdin, reads the replies under the wall
  clock, and kills the child when the clock runs out.
- One child per request. A request names one document and a list of calls
  on it, which the child runs in order, stopping at the first error. This
  refines 1.4 design §13 ("names one `Document` method"): sending a 25 MB
  document once per method would double the work of preparation.

### 10.2 Protocol (stdin and stdout)

Every message is a frame: one tag byte, a 4-byte big-endian length, then
that many bytes. `J` frames hold UTF-8 JSON (`serde_json`, unknown fields
refused), `B` frames raw bytes.

- **Request:** one `J` frame `{"v": 1, "calls": [...]}`, then one `B` frame
  with the document. Calls:
  - `open`: the page list (`PageInfo`);
  - `has_signatures`;
  - `form_fields`;
  - `remove_form_fields`: its output becomes the document that later calls
    of the same request use;
  - `find_anchors {queries}`;
  - `stamp_check {text}`: `stamp_all_pages`, keeping only the outcome;
  - `render {page, size}`: the child encodes the pixels as PNG, so only the
    compressed image crosses the pipe and the encoder runs under the limits.
- **Replies:** per call one `J` frame, `{"ok": ...}` or
  `{"err": "<PdfError variant>"}` with the variant's numbers only; after an
  `ok` of `remove_form_fields` or `render`, one `B` frame with the bytes.
  Then `{"done": true}`, and the child exits with 0.
- **Bounded replies.** The parent passes the caps the child must keep:
  `find_anchors` carries `max_matches_per_query` (1001) and
  `max_matches_total` (10,001), one above the limits of §6.5 and §5.3, and
  the child answers `{"err": "TooManyMatches"}` instead of a longer list;
  `form_fields` carries `max_fields` (10,001, one above the tab limit of
  §5.3) and `max_reply_bytes` (8 MiB), and the child answers
  `{"err": "TooManyFields"}` when the widgets pass the first or the reply
  it has built passes the second (a form with that much text is not one
  that can become tabs); both are `INVALID_REQUEST_PARAMETER` on the
  document, as the tab limit is. `render` carries its byte cap. `open`'s
  page list has no bound in 1.4 design §3.5: with widths and heights
  written as full-precision floats (about 90 bytes a page) it stays within
  the 4 MiB cap up to about 45,000 pages, and a file with more gives `TooLarge`, which
  fails the document safely (`PDF_VALIDATION_FAILED`).
- **Frame caps**, derived from those bounds, because the child has read a
  hostile file:

  | Reply | Cap |
  |---|---:|
  | `form_fields` (`J`): the child's own `max_reply_bytes` | 8 MiB |
  | any other `J` frame (at most 10,001 matches of about 150 bytes; a page list of about 90 bytes a page) | 4 MiB |
  | `remove_form_fields` (`B`) | twice `api.document_max_bytes` |
  | `render` for `page_image` (`B`): 32 million pixels, 3 bytes each | 100 MiB |
  | `render` for `GET …/pages` (`B`, §8.2) | 16 MiB |

  The parent reads a frame's length before its body; one over its cap is
  not read: the child is killed and the outcome is `TooLarge`, the
  document's fault like a limit (§10.3), not a server fault.
- **Other checks:** the replies must match the calls in number and kind;
  the PNG must start with its signature and its header must give the size
  asked for. Anything else is a protocol fault.
- No library type crosses the pipe as such: both sides use the protocol's
  own `serde` types in `apps/signxline`, built from and into the library's
  and the trait's types. The library stays without serialisation.

### 10.3 Outcomes

| What the parent sees | Outcome | Logged |
|---|---|---|
| All replies, exit 0 | the results | — |
| A `PdfError` reply | that error, mapped as §11.2 | variant |
| Killed by `SIGXCPU` or `SIGKILL` after its CPU limit | `Limit(Cpu)` | warn |
| Wall clock passed, killed by the parent | `Limit(Wall)` | warn |
| Killed by `SIGABRT` | `Aborted`: Rust aborts both on an allocation that fails under `RLIMIT_AS` and on a stack overflow, and the parent cannot tell them apart | warn |
| A frame over its cap (§10.2) | `TooLarge` | warn |
| Any other exit or signal before `done` | `Crashed` | warn, with the signal or code |
| A protocol fault after a normal exit | `Protocol`, answered as a server fault (`500`) | error |
| The child cannot be started | `Unavailable`, `500` | error |

No log line holds bytes of the document or of a reply. A limit, an abort, an
oversized reply or a crash is the document's fault, never the server's: the request fails, the slot is
freed and the next request starts a fresh child.

### 10.4 Limits and configuration

A new `render` section (in `apps/signxline`'s configuration, checked with
the others at start):

| Key | Default | Range |
|---|---:|---|
| `send_workers`: slots for inline preparation (sends, tabs after the send) | 2 | 1 to 64 |
| `job_workers`: slots for the `prepare_envelope` job | 1 | 1 to 64 |
| `image_workers`: slots for the page operations | 2 | 1 to 64 |
| `memory_mib` (per child) | 2048 | 256 to 65,536 |
| `prepare_cpu_secs`, `prepare_wall_secs` (per document) | 20, 30 | 1 to 600 |
| `image_cpu_secs`, `image_wall_secs` (per request) | 10, 15 | 1 to 600 |
| `allow_unenforced_memory_limit` | false | §10.5 |

The memory default leaves room for the 1 GiB of decoded content the stamp
may hold (1.4 design §3.5) beside a 25 MB document. The CPU and wall limits
are per child; the send budget of 1.3 still bounds a whole preparation, and
waiting for a slot counts against it. The three kinds of slot are separate,
so page requests and background jobs cannot hold the slots a send waits
for. Each process (`api`, `worker`, `all`) has its own slots (a process
without the API role starts no `send_workers` or `image_workers`), so the
memory children may use is at most the sum of its slots times `memory_mib`
per process (10 GiB with the defaults for `all`); the README says so.

### 10.5 Platforms

- **Linux** is the platform the server is built and tested for (CI runs on
  Ubuntu). Every limit of §10.1 applies.
- **macOS and other Unix systems:** `RLIMIT_AS` is not reliably enforced, and
  `PR_SET_PDEATHSIG` does not exist. CPU and wall-clock limits apply; the
  memory limit does not. `serve` refuses to start there unless
  `render.allow_unenforced_memory_limit` is `true`, and then logs a warning
  at start. Guards fail closed. So `make dev` refuses to start on a Mac until
  a contributor sets that key, or its `SIGNXLINE_*` override, on purpose;
  the plan decides whether `examples/dev.yaml` sets it (it is a development
  file only) and the README says which.
- **Windows:** only the wall clock applies, under the same setting. Job
  objects are left for later (§2).
- The desktop app does not use this worker (1.4 design §3.5; Plan 4.2
  decides).

### 10.6 Metrics

`signxline_render_seconds` (histogram, label `kind`: `prepare`, `image`,
`pages`), `signxline_render_failures_total` (label `reason`: `cpu`, `wall`,
`aborted`, `too_large`, `crashed`, `protocol`, `pdf`), `signxline_render_slots_waiting`
(gauge) and `signxline_page_image_cache_total` (label `result`: `hit`,
`miss`). No label holds an ID or a document value. [Who builds
what](../../paths/design-owners.md) proposes render metrics for 1.4b.

## 11. Crates and errors

### 11.1 Layout

- **`crates/signxline-core`:** the tab model (types, fields, checks, default
  sizes, units), anchor placement from matches, the transform mapping from
  plain field records, numerical values and `localePolicy`. No I/O, no
  dependency on `signxline-pdf`: it takes plain numbers and strings.
- **`crates/signxline-api`:** the seven operations, the tab parts of the
  existing ones, the new `Preparer`, and the trait `Renderer` with its
  request and result types. Tests use an in-process `Renderer` that calls
  `signxline-pdf` directly (a dev-dependency); `serve` never can, because
  `ApiState` takes a `Renderer` and the app builds only `RenderPool`.
  1.3's `Preparer` signature changes; its test doubles change with it,
  their assertions do not.
- **`crates/signxline-store`:** the migration and `Tx` methods of §12.
- **`apps/signxline`:** the `render-worker` subcommand, the protocol,
  `RenderPool`, the `render` configuration, the `prepare_envelope` job
  handler, the metrics, the build ID (§9.2). Its new normal dependencies:
  `signxline-pdf` (the child calls the library), `png`, `rustix` and
  `sha2` (open question 3).
- **`crates/signxline-pdf`:** unchanged.

### 11.2 Errors

Codes the public pages list, used with their meaning there:

| Code | When |
|---|---|
| `PDF_VALIDATION_FAILED` | `PasswordRequired`, `UnsupportedEncryption`, `Malformed`, `NoPages`, `CannotRewrite`, `UnsupportedText` in the stamp check, `TooComplex`, `Internal`, a worker limit, abort, oversized reply (`TooLarge`) or crash while opening or checking a document |
| `UNABLE_TO_LOAD_DOCUMENT` | a signed document with `transformPdfFields` (§7.1); a preparation past the send budget (1.3, unchanged) |
| `ANCHOR_TAG_PROCESSING_FAILURE` | the anchor search of a document fails or passes a limit (§6.4); `TooManyMatches` is `INVALID_REQUEST_PARAMETER` (§6.5), and so is `TooManyFields` (§10.2) |
| `PAGE_IMAGE_NOT_FOUND` | no such page, or its render fails or passes a limit (§8.1) |
| `DOCUMENT_DOES_NOT_EXIST`, `INVALID_RECIPIENT_ID`, `INVALID_REQUEST_PARAMETER`, `ENVELOPE_INVALID_STATUS`, `NOT_IMPLEMENTED_IN_THIS_RELEASE` | as 1.3 uses them |

signxline's own codes, in D-0149, the matrix and `ALL_CODES`:

| Code | When |
|---|---|
| `ANCHOR_STRING_NOT_FOUND` | an anchor with no match and without `anchorIgnoreIfNotPresent` |
| `TAB_DOES_NOT_EXIST` | a `PUT` or `DELETE` of a `tabId` the recipient does not hold |

Messages are signxline's own and name only IDs, the field path and the
error kind ("exceeds the processing limits"), never an anchor string, a
value or a field name of the document. Statuses follow D-0006 (`400`),
plus `503` for §8.4.

## 12. Data

One new migration, the same in both folders, **numbered at merge time**
(CONTRIBUTING, "Migration numbers"): written as `NNNN_pdf_server.sql`
while the work runs, renamed to the next free number before merging. No
merged migration changes.

- `envelope`: add `envelope_id_stamping` (bool, default false),
  `preparation_error_code` and `preparation_error_document_id` (both null),
  and `preparation_blocked` (bool, default false; §9.2).
- `document`: add `transform_pdf_fields` (bool, default false for every
  existing row: 1.3 kept only the envelope's flag, set when any document
  asked, so the per-document choice cannot be recovered; §9.2 says what
  happens to such drafts), `assign_tabs_to_recipient_id` (null),
  `working_blob_id` (null, references `blob`, unique; the `pdf_blob` of SP1
  design §4), `prepared_build` (text, null: the build ID of the server that
  prepared it, §9.2; null is "not prepared") and `page_count` (null).
- The same migration gives every draft whose envelope flag is set the
  `preparation_error` and `preparation_blocked` of §9.2, and enqueues
  nothing.
- `document_page`: envelope, document, page number, `page_id` (GUID,
  unique), displayed width and height in points (real), rotation. Primary
  key (envelope, document, page); deleted with its document. This is the
  `page_sizes` of SP1 design §4.
- `tab_anchor`: the anchor sources of §6.6. Envelope, `source_id` (the
  first tab's `tabId`), recipient, tab type, the anchor fields, the other
  sent fields (JSON), state (`pending`, `placed`, `absent`). Deleted with
  its recipient.
- `tab`: envelope, `tab_id` (GUID, unique), recipient, type, `parent_tab_id`
  (a radio's group), `origin` (`fixed`, `anchor`, `transform`),
  `anchor_source_id` (null unless `anchor`), `transform_document_id` (null
  unless `transform`), `document_id`, `page`, `x`, `y`, `width`, `height`
  (integers; null only on a radio group), `label`, `value`, `locked`,
  `required`, `tab_order`, `props` (JSON of the type's other fields). Deleted
  with its recipient; indexes on (envelope, recipient) and (envelope,
  document, page).
- `page_image`: envelope, document, `rendered_blob_id` (the working copy or
  original that was rendered; references `blob`, `ON DELETE CASCADE`),
  page, width in pixels, height, `blob_id` (the image, unique). Primary key
  (`rendered_blob_id`, page, width) (§8.3); deleted with its document too.

SQLite and PostgreSQL get the same columns with their own types, as 0004
does. Every new `Tx` method takes the account and filters by it, and has
`storetest` cases on both drivers, among them: the compare-and-set of a
preparation racing a tab change, the reset of anchors on a document change,
the cascade of a recipient's tabs, the page-image race, and the purge of a
draft with working copies and cached images. The purge and the blob sweep
know the two new kinds of blob.

## 13. Security

- Every byte of a document is parsed only in the child (SP1 design §13).
  The parent reads PDF headers (1.3) and PNG headers, nothing else.
- The child's replies are untrusted (§10.2).
- `Debug` of the new types shows lengths and IDs only: no tab value, label,
  anchor string, field name or value, no bytes. A test per type checks it,
  as 1.3 does for `PreparedInput`.
- The log test of 1.3 is extended: a create with tabs, anchors, a
  transformed document and a page request must not log a value, an anchor
  string, a field value or image bytes.
- Page images get the same headers as document downloads where they apply
  (`nosniff`; `Content-Disposition: inline`), and `Cache-Control: private,
  no-store`, because they show the document.
- The limits of §5.3, §6.5, §8 and §10.4 bound every request; each has a
  test at its edge.

## 14. Testing

- **Core (unit):** each tab type's checks, defaults and sizes (D-0003);
  units and rounding; anchor placement for both alignments, all units and
  negative offsets, on the four rotations; off-page refusal; the transform
  mapping for every fragment (any case), every kind without a fragment, and
  each refusal; recipient choice; `numericalValue` bounds, every listed
  currency format, a mismatched pair, each culture and currency row and
  `useLongCurrencyFormat`.
- **Worker (in `apps/signxline`, with the real binary,
  `CARGO_BIN_EXE_signxline`):** the protocol round trip for each call; from
  a fake child, a frame one byte over each cap of §10.2 (`TooLarge`, the
  document's error, the child killed) and one exactly at it (read), and a
  reply of the wrong kind (`Protocol`); `find_anchors` with a
  one-character anchor in a document with more matches than the cap
  (`TooManyMatches`); `form_fields` on a built form of 10,002 widgets, and on
  one whose reply passes 8 MiB (`TooManyFields`); `open` on a built file of
  80,000 empty pages (`TooLarge`, the document refused, the next request
  served); a child started by the spawner thread exits when the
  parent is killed, and one whose parent ID does not match exits at once;
  and the brief's limit test: a PDF the test builds that draws one form
  XObject a million times passes a 1-second CPU limit; the same file with a
  high CPU limit passes a 2-second wall clock; a render of 32 million pixels
  under a 256 MiB memory limit passes it (`Aborted`). After each, the same pool renders
  a normal page. The panic hook prints nothing (unit test). Linux only; the
  tests say so with `cfg`.
- **Store:** §12.
- **HTTP:** each new operation's success and each error it can return; tabs
  of all 18 types through every path of Done-when 1; anchors (found, not
  found, ignored, hidden text, two documents, after the send); a transformed
  form with every field kind, `tabLabel` matching and
  `assignTabsToRecipientId`; a signed form refused; preparation of a draft
  by the job, its sticky error and its clearing; a draft's recipients
  changed after a transform (tabs made again for the new recipient); the
  migration's handling of drafts and sent envelopes from before it; a mark
  with another build ID: a draft is prepared again, a sent envelope is not;
  a fixed tab added after the send to a document without pages is checked
  against the pages `open` stores; page
  images at each width, `dpi`, `max_width`/`max_height`, a page out of
  range, the cache hit, no stale image after a working copy is written or a
  document replaced, and a render racing a preparation; `GET …/pages` at its
  byte budget: a window of pages whose images pass 16 MiB together ends
  early with `nextUri`, one whose single first page passes it still returns
  that page, and no answer holds more than the bound of §8.2; a page request
  while every image slot is busy does not delay a send.
  These use the in-process `Renderer` and the PDFs the 1.4a tests build.
- **Contract:** every JSON response against `api/esignature.yaml` (1.3);
  `page_image` by its `Content-Type` and PNG signature.
- **Isolation:** every operation of §4 with another account's token, a
  non-admin who is not the sender, and a token without `signature`, each
  paired with a success (1.3 design §10).
- **`make test-pg`** for the store, **`make test-s3`** for the cached images
  and working copies.
- **SDK smoke** (by hand, as in 1.3): per SDK, create an envelope with a PDF,
  a fixed and an anchor `signHereTabs` and a `textTabs`, list recipients with
  `include_tabs`, read a recipient's tabs, and fetch a page image, with the
  same SDK images as 1.3's smoke run.

## 15. Delivery

One pull request, `Closes #6` (AGENTS.md, "Other rules"), its work in commits
that each build and pass the checks: the contract and `operations.yaml`;
the core tab model; numerical values; anchor placement; the transform
mapping; the migration and store; the worker protocol and child; the pool,
its limits and configuration; the preparer and the `prepare_envelope` job;
the tab operations; the page operations and cache; isolation, logs and SDK
smoke; docs (decisions, matrix, design owners, README).

Documents changed with it: `docs/compat/decisions.md` (D-0003, D-0145 to
D-0149; the note that D-0003 is not written yet goes), `docs/compat/matrix.md`
(tabs, anchors, transform, pages, the two own codes; the transform row
says that adding or deleting a tab that did not come from a transform, or
changing such a tab's `tabLabel` or `value`, makes the transformed tabs
again, so edits to them
are lost and they get new `tabId`s; `envelopeIdStamping`
and tabs leave the "ignored" row), `docs/paths/design-owners.md` (the rows
this spec settles: preparation, `pdf_blob`, the `tab` table, render
metrics; form data as the maintainer answers; and a note on the row of
page images that WebP moves to 1.5 if the maintainer agrees to open
question 2, since 1.4 design §2 and §7 gave the encoding to 1.4b), and the
README's configuration section.

## 16. Sources

- `docusign/OpenAPI-Specifications` (MIT), commit `858a3ae5`, the spec
  file: the seven operations of §4 and their parameters; the definitions
  `tabs`, `EnvelopeRecipientTabs`, `EnvelopeDocumentTabs`, the 18 tab
  definitions, `radio`, `listItem`, `localePolicyTab`, `document`
  (`transformPdfFields`, `assignTabsToRecipientId`), `envelopeDocument`,
  `page` and `pageImages`. Read 2026-12-21 from the cache `make api` keeps.
- developers.docusign.com, read 2026-12-21, summarised in our own words:
  `…/esign101/concepts/tabs/` (no default sizes, no limits),
  `…/concepts/tabs/auto-place/` (offsets, units, alignment, every instance,
  an error when not found, hidden anchors recommended, no limits, no code),
  `…/concepts/tabs/pdf-transform/` (name fragments, property mapping,
  `assignTabsToRecipientId` defaulting to 1, case-sensitive `tabLabel`
  matching, the prefix written `Docusign`, a field without a fragment
  becoming a data field), `…/concepts/tabs/fixed/` (points from the top-left,
  integers, negative positions an error, no default sizes),
  `…/concepts/tabs/number-fields/` (§5.5), `…/esign101/error-codes/`
  (statuses only) and `…/error-codes/troubleshooting-common-errors/`
  (`ANCHOR_TAG_PROCESSING_FAILURE`, `PAGE_IMAGE_NOT_FOUND`,
  `PDF_VALIDATION_FAILED`, `UNABLE_TO_LOAD_DOCUMENT`,
  `ONESIGNALLSIGN_NOT_SATISFIED`).
- The reference pages of the seven operations, read 2026-12-21, which go into
  `api/operations.yaml`:
  `…/reference/envelopes/enveloperecipienttabs/list/`, `…/create/`,
  `…/update/`, `…/delete/`; `…/reference/envelopes/envelopedocumenttabs/get/`;
  `…/reference/envelopes/envelopes/getpageimages/` and `…/getpageimage/`.
  Only the first part of each was read (the pages are long). What this
  spec takes from them: the index page of EnvelopeRecipientTabs (tabs on
  signers and in-person signers; the nine types of §5.3 whose values cannot
  be set; its contradiction on lists), read again 2026-12-21 for those
  points; `list` (`include_anchor_tab_locations` and `include_metadata`); `create` (`201`, integer positions at 72 DPI,
  500-character `tabLabel`, some anchor fields in a `POST` only); `update`
  (`200` with `errorDetails`, drafts, recipients in `created` only);
  `delete` (drafts, `200`); `envelopedocumenttabs/get` (`page_numbers` as
  single page numbers); `getpageimages` (`dpi` 1–310, default 94, `pages`
  fields, `thumbnail`, `prefer_svg`); `getpageimage` (no `dpi` range or
  default, `max_*` recalculating the dpi). Anything else the spec says
  about these operations is unconfirmed until the rest is read.
- **Rule for the rest:** the plan's first task reads the rest of each page.
  Anything found there that changes behaviour this spec describes comes
  back as a change to this spec, reviewed like the spec itself, before the
  plan builds on it.
- ISO 32000-2 (interactive forms, page boxes); the PNG specification (ISO/IEC
  15948); Linux `setrlimit(2)` and `prctl(2)`.
- No SDK or example code was needed. No DocuSign account, web app, signing
  page or email was observed. No AGPL or GPL PDF code was consulted.

## 17. Decisions to log

| ID | Decision |
|---|---|
| D-0003 | Default tab sizes of §5.4: sign here 140 × 40 and initials 56 × 40, both times `scaleValue`; text types and lists 120 × line height; notes 200 × 3 lines; check boxes and radios 12 × 12; line height `ceil(1.5 × fontSize)` with `fontSize` 11 when none is sent. |
| D-0145 | The tab model where the docs are silent: the 18 types and the fields stored, ignored and refused (§5.1, §5.2), `documents[].tabs` refused; integer positions whose top-left must lie on the page, the anchor winning over a position; tabs on signers only, refused on carbon copies, ignored on certified deliveries; after the send, tabs changed (`POST`, `PUT`, `DELETE`) only for recipients still `created`, as the update reference page allows, so narrower than D-0133 for recipients; the values of sign here, initial here, date signed, full, first and last name, email address, company and title ignored (the index page marks them as not settable), list items pre-selectable although that page contradicts itself on lists; `numericalValue` accepted plain or with comma groups and answered with them and two decimals; a `number` value in the sign style of the negative format; the limits of 10,000 tabs and 4000-byte values; `include_anchor_tab_locations` and `include_metadata` ignored, on `GET /envelopes/{envelopeId}` too, all tabs always answered; `include=tabs` without `recipients` changes nothing; `numericalTabs` values and bounds, mismatched formats refused, the culture table (`en`, `fr`, others as `en`, `en` standing in for the sender's locale policy) and the currency-symbol table of §5.5. |
| D-0146 | Anchors: every document searched, `documentId` not limiting; `right` alignment at the right edge of the last glyph; `points` accepted as `pixels`; decimal offsets rounded once; off-page matches fail; 200 characters, 100 queries, 1000 matches; placed anchors reset when a draft's documents change, with new `tabId`s for later matches. |
| D-0147 | `transformPdfFields`: the `Docusign`/`eSign` prefix and fragment compared without regard to case, anywhere in the name; a name without a fragment a `text` tab whatever the kind, push buttons and hidden fields left out; types outside the 18 refused; field value over default value; `tabLabel` matching gives the value to the sender's tab; other tabs to `assignTabsToRecipientId`, else recipient 1, else the first signer; transformed tabs made again when a draft's recipients change, and whenever a tab that did not come from a transform is added or deleted or its `tabLabel` or `value` changes (§9.2), while the caller's own changes to transformed tabs clear nothing: edits to transformed tabs are lost only on such a remake, and they get new `tabId`s, which the matrix row says too; signed documents refused; a working copy only for transformed documents (SP1 §7 asks it for all), kept beside the original; the per-document flag of drafts from before this plan. |
| D-0148 | Page images: PNG only, WebP left to 1.5 (1.4 design §2 and §7 gave it to 1.4b), `prefer_svg` ignored; `dpi` 1–310, default 94, as documented for `Pages_GetPageImages` and applied to `Pages_GetPageImage` too; in `GET …/pages` the answered `dpi`, `width` and `height` are those of the image after its lowering; maxima and the library limit lower the scale instead of failing; `GET …/pages` carries base64 images in `imageBytes`, 10 a window, at most 1600 pixels wide and 4 million pixels each and 16 MiB a window; `start_position=thumbnail` refused; GUID `pageId`s; the cache keyed by the rendered blob, for the three widths and the default only; `nocache` and `show_changes` ignored; separate image slots and `503` when none is free in time. |
| D-0149 | The worker and errors: the mapping of §11.2, oversized replies and aborts counted as the document's fault; the own codes `ANCHOR_STRING_NOT_FOUND` and `TAB_DOES_NOT_EXIST`; the stamp check at preparation; a send reusing what is still marked prepared, marks cleared by the changes of §9.2's table and, on a draft, valid only for the build (SHA-256 of the executable, read through `/proc/self/exe` on Linux; `serve` refuses to start if it cannot be read) that set them, after the send valid whatever build set them, with no re-preparation after the send (only `open` for documents without pages, anchors and the check of new fixed tabs) (SP1 §6.2 says a send always runs again); envelopes from before this plan, drafts with the envelope-level transform flag blocked until their documents change; `TooManyFields` (more than 10,001 widgets, or a reply over 8 MiB, which a legitimate form of 10,000 fields averaging more than about 800 bytes of JSON each also meets) and a page list over its cap (about 45,000 pages) refusing the document; the default limits and the three kinds of slot; `serve` refusing to start where memory cannot be limited unless the setting allows it. |

Each entry cites what the public pages say, or that they are silent
(CLEAN_ROOM, "Provenance"). The six IDs are all this item has; a further
point goes into one of these entries rather than a new ID.

## 18. Open questions

For the maintainer, on the issue or the pull request; the spec goes ahead
on the first answer in each case as a proposal:

1. **Form data.** Who builds what proposes `GET …/form_data` for 1.4b, but
   the brief does not name it. Should 1.4b add it (one read-only operation
   over the tabs, conformance scenario 9)? *Proposed: no, unless you say
   so; then it is one more operation and one more commit.*
2. **WebP.** SP1 design §7 asks for WebP with a PNG fallback, and 1.4 design
   §2 gives the encoding to 1.4b. The spec file lists only `image/png` for
   `page_image`, the only pure-Rust WebP encoder (`image-webp`, MIT OR
   Apache-2.0, not in `Cargo.lock` yet) writes lossless files only, and lossy
   WebP needs a C library. *Proposed: PNG only now; 1.5 adds WebP when it
   can measure the signing page against its budget.*
3. **New direct dependencies** of `apps/signxline`, all three already in
   `Cargo.lock` and under licences of the first bullet of "Approved
   licences": `rustix` (Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR
   MIT), features `process` (`setrlimit`, `set_parent_process_death_signal`,
   `getppid`) and `thread` (`set_no_new_privs`), so no `unsafe` code;
   `sha2` 0.11 (MIT OR Apache-2.0, already a workspace dependency of four
   crates) for the build ID of §9.2; and `png` (MIT OR Apache-2.0), today a test dependency of
   `signxline-pdf`, to encode page images in the worker. `deny.toml` does
   not change. Are they acceptable?
4. **The anchor error code.** No public page names the code for an anchor
   that is not found. Is a code of our own (`ANCHOR_STRING_NOT_FOUND`)
   right, or do you know a public source for one?
5. **Transformed fields.** (a) Fields that name types outside the 18
   (`EnvelopeID`, `SSN`, `ZIP5`, approve, decline, view, attachments) fail
   the document. Is that preferred to making them text tabs? (b) A field
   without a fragment becomes a `text` tab whatever its kind, as the public
   page says, so a plain check box becomes a text tab. Would you rather map
   such fields by their PDF kind (check box, radio group, list, sign here)?
   That would be a documented difference in the matrix. *Proposed: (a) yes;
   (b) follow the page.*
6. **Recipient of transformed tabs.** The public pdf-transform page says
   `assignTabsToRecipientId`, default 1; SP1 design §7 says the first
   signer. §7.3 uses the page and falls back to the design. Agreed?
7. **Platforms.** The server refuses to start outside Linux unless memory
   limits are switched off on purpose (§10.5). Agreed?
8. **`imageBytes`.** The spec file and the reference page call it "the
   number of image bytes", while the operation "returns images". §8.2 puts the base64 image there, bounded. Would you rather
   it held the image's length in bytes, with no image (the cheaper
   reading)?

## 19. Risks

| Risk | Effect | Answer |
|---|---|---|
| Process start per request is slow under load | Page images lag | Cache (§8.3), metrics (§10.6); a pool can replace it behind `Renderer` |
| `RLIMIT_AS` counts address space, not memory used | A file is refused below the real limit | Generous default, configurable; the child is single-threaded |
| DocuSign aligns `right` anchors differently | Right-aligned tabs sit one anchor-glyph off | One function in core; D-0146 |
| Default sizes differ from DocuSign's | Tabs look larger or smaller | D-0003; one table in core |
| A document change on a draft loses edits to later anchor matches | Surprise for a sender editing drafts | Documented in D-0146 and the matrix |
| Preparation of large envelopes passes the send budget | Sends fail | Documents prepared once are not prepared again; drafts prepare in the background; sends have their own slots |
| A large reply is held by the parent | Memory of the API or worker process | Every reply has a cap of §10.2 (at most 16 MiB of JSON, or a rewritten file or image), times the slots |
| A hostile file finds a hole in the child | Code runs as the server's user in a process without privileges to gain | No new privileges, no file writes, limits; seccomp is a later step (§2) |
