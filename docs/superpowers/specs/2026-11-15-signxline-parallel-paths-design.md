# signxline — Design: parallel work paths for multiple contributors

Status: draft for maintainer approval (2026-11-15).

## Intent

More than one person now works on signxline: klynicol landed Plan 1.1 Task 1
(PR #1) and is carrying the rest of Plan 1.1. Sub-project 1
(`2026-11-06-signxline-breakdown-estimates.md` §2, Plans 1.1–1.8) is written
as one ordered queue, and CONTRIBUTING tells people to "pick up the next
unfinished item". A second contributor can't tell what is safe to start, and
two people could build the same plan without knowing.

This design splits the rest of sub-project 1, and the plans of sub-projects
2–4 (templates and console, accounts and identity, the desktop app), into
claimable items, each with a short brief and a GitHub issue, and makes every agent session start by
asking which item to work on. It ports the parallel-paths system from
zeroauthy (PR #13) and salescompel (`docs/paths/`), adjusted for how early
signxline is.

## Goals

- Every remaining plan in sub-projects 1–4 (breakdown §2–§5) has a short
  brief a contributor can claim and turn into a full spec and plan.
- A second contributor has something to start today, while Plan 1.1 is still
  in progress.
- Two contributors never work on colliding items at once, and nobody starts
  an item before what it needs has merged.
- Claims are visible on GitHub to the maintainer and every agent.
- An agent session starts by showing the free items and asking which one to
  work on. Finishing an item ends with "what is next?".
- Parallel branches can't merge a database migration out of order, and don't
  collide on decision IDs.

## Non-goals

- Full specs or implementation plans for the items. Contributors write them
  with the existing brainstorming → spec → plan workflow in CONTRIBUTING.
- Re-deciding scope. The briefs restate the breakdown row for each plan,
  plus the sub-project 1 design sections or roadmap §7 text, nothing more.
- Sub-project designs for 2–4. None exists yet. Each brief there says so and
  lists the sub-project-level questions its spec has to settle with the
  maintainer.
- Items for sub-project 5 (long tail). It is open-ended and chosen from what
  users ask for. The paths README lists it as "later".
- A project board, milestones, or a DCO check in CI. (Both reference repos
  have a `dco` workflow; signxline has none. It can be added separately.)

## Anti-goals

- A claim system so heavy that contributors skip it.
- Briefs that quietly change scope. A scope question goes in the brief's
  "Decisions needed" list.
- A split of Plan 1.4 that leaves `signxline-pdf` depending on another
  signxline crate (design §3.2 forbids it).

## Approaches considered

The system itself (hybrid of tracks and per-plan items, claims on GitHub
issues, short briefs) is taken from zeroauthy and salescompel as the
maintainer asked; their designs record why it beat pure per-plan items, pure
tracks, a status table in the repo, and full specs up front.

What signxline had to decide is what a second person can start today, since
Plans 1.2, 1.3 and 1.4 all wait on 1.1:

1. **Keep 1.1 whole and split 1.4 (chosen by the maintainer, 2026-11-14).**
   klynicol keeps Plan 1.1 as one claimed item. Plan 1.4 splits into a
   library half that needs only the merged workspace and the spikes, and a
   server half that waits for 1.3. One more item is free today.
2. **Split 1.1 by task** (storage, then server and CLI). More items, but the
   second half leans on the first, so it is mostly still a queue, and it
   cuts across work already in progress.
3. **No splitting.** Simplest, but everyone except the 1.1 holder waits.

The maintainer also asked (2026-11-15) for the bigger milestones, such as
the desktop app, to be broken out the same way. So sub-projects 2–4 get
items now rather than a "later" note. That frees one more item today: the
desktop shell (4.1) needs nothing from the server.

## Design

### Items: sub-project 1 (core API server)

Items keep their plan numbers. Plan 1.4 becomes 1.4a and 1.4b.

| Item | Contents | Needs |
|---|---|---|
| 1.1 Foundation | as the existing plan; Tasks 2–10 remain | 1.0 (done) |
| 1.2 OAuth and accounts | breakdown §2 row; design §5 | 1.1 |
| 1.3 Contract and envelopes | breakdown §2 row; design §2.2, §4, §6, §7 | 1.1, 1.2 |
| 1.4a PDF engine library | the `signxline-pdf` crate, with no dependency on any other signxline crate: page rendering at several resolutions, text extraction with positions, anchor matching and positions, reading AcroForm fields for `transformPdfFields`, envelope-ID stamping as a PDF operation, the corpus of 200+ PDFs, fuzzing | 1.0 (done) |
| 1.4b PDF engine in the server | everything in 1.4 that needs the store or the API: the tab model for the 18 tab types, anchor tabs and `transformPdfFields` on envelope create, the page and page-image endpoints, the sandboxed render worker | 1.3, 1.4a |
| 1.5 Signing experience | breakdown §2 row; design §9, §12 | 1.3, 1.4b |
| 1.6 Completion and evidence | breakdown §2 row; design §10 | 1.4b, 1.5 |
| 1.7 Connect and conversion | breakdown §2 row; design §7, §11 | 1.3 |
| 1.8 Conformance and release | breakdown §2 row; design §15.2 | all above |

The 1.4 split is by dependency: anything that compiles and tests with only
PDF files as input is 1.4a; anything that needs accounts, envelopes, HTTP or
jobs is 1.4b. The 1.4a claimant writes one spec for the whole of Plan 1.4, so
the crate's public API is designed with its consumer in view, and one plan
for 1.4a. The 1.4b claimant writes the 1.4b plan from that spec.

### Items: sub-projects 2–4

Contents are the breakdown's rows (§3–§5), unchanged. "SP1" in the Needs
column means all of sub-project 1, that is, item 1.8 has merged.

| Item | Needs |
|---|---|
| 2.1 Templates API | SP1 |
| 2.2 Template format | SP1 |
| 2.3 Sending console | SP1, 2.2 |
| 2.4 Responsive signing | SP1, 2.2 |
| 2.5 Workflow features | SP1 |
| 2.6 Conformance (sub-project 2) | 2.1–2.5 |
| 3.1 Bring-your-own OIDC | SP1 |
| 3.2 Users and permissions | SP1 |
| 3.3 Brands and signing groups | SP1 |
| 3.4 SMS and phone | SP1 |
| 3.5 Account settings | SP1 |
| 3.6 Hosted operations | SP1 |
| 4.1 Desktop shell and packaging | nothing |
| 4.2 Offline fill and sign | 4.1, 1.4a, 1.6 |
| 4.3 Template editor | 4.1, 2.2 |
| 4.4 Starter library | 2.2 |
| 4.5 Import | 4.3 |
| 4.6 Server connection | 4.1, SP1 |

Sub-project 5 (long tail) gets no items. The README lists it under "Later";
its areas become items when the maintainer picks them.

### Tracks

A track fixes the order of its items and the code they touch. One item per
track is in progress at a time.

| Track | Items, in order | Code area |
|---|---|---|
| F — Foundation | 1.1 | `signxline-core`, `signxline-store`, `apps/signxline` |
| A — API | 1.2 → 1.3 → 1.7 | `signxline-oauth`, `signxline-api`, `signxline-connect`, `signxline-convert`, `api/` |
| P — PDF | 1.4a → 1.4b → 1.6 | `signxline-pdf`, render worker, completion and sealing |
| U — Signing UI | 1.5 | `apps/signing-ui`, email |
| R — Release | 1.8 | conformance harnesses, release build |
| T — Templates and console (each item independent) | 2.1; 2.2; 2.3; 2.4; 2.5; 2.6 | templates API, `signxline-templates`, the console app, reflowed signing, workflow jobs |
| I — Accounts and identity (each item independent) | 3.1; 3.2; 3.3; 3.4; 3.5; 3.6 | identity, permissions, brands, SMS, settings, hosted operations |
| D — Desktop | 4.1 → 4.2 → 4.3 → 4.5 → 4.6; 4.4 (independent) | the Tauri app; 4.4 is template content |

Independent items are limited only by their Needs column. They ignore the
track rule and don't count toward it. Tracks T and I are independent
throughout because the breakdown says those plans don't lean on each other
beyond the dependencies listed.

Free on the day this lands: **1.4a** and **4.1**. Plan 1.1 is claimed by
klynicol. When 1.1 merges, 1.2 is free; then 1.3; then 1.4b and 1.7 at once;
then 1.5. Once sub-project 1 is done, 2.1, 2.2, 2.5 and all of 3.1–3.6 open
together.

### Files

- `docs/paths/README.md`: what is free today, the item and track tables, the
  claim rules, the numbering rules, the session protocol, and a "Later"
  section for sub-project 5 (roadmap §7.5).
- `docs/paths/plan-<N.N>-<slug>.md`: one brief per item (27), about a page:
  - track, dependencies, the issue link
  - scope, restating the breakdown row and naming the design sections
    (sub-project 1) or the roadmap §7 text (sub-projects 2–4)
  - out of scope
  - code areas it is likely to touch
  - decisions needed from the maintainer
  - reserved decision IDs
  - how to start: spec path
    `docs/superpowers/specs/YYYY-MM-DD-signxline-plan-<N.N>-<slug>-design.md`,
    plan path `docs/superpowers/plans/YYYY-MM-DD-signxline-plan-<N.N>-<slug>.md`,
    branch `plan-<N.N>-<slug>` on the contributor's fork
  The 1.1 brief points at the existing plan and says it is in progress.
  Briefs in sub-projects 2–4 say that no sub-project design exists, so a
  full spec is required, and list the sub-project-level questions (from
  roadmap §9 and §10) under "Decisions needed".
- `AGENTS.md`: gains who the maintainer is and the session protocol, above
  the existing sections, which stay as they are.
- `CONTRIBUTING.md`: "pick up the next unfinished item" becomes "claim an
  item listed in `docs/paths/`"; a claim step is added to the workflow; a
  short "Migration numbers" paragraph is added.
- `README.md` (Status), the roadmap §7 and the breakdown §2 each get one
  line pointing to `docs/paths/` (the breakdown once, at the top). Their content and history stay.

### GitHub

- Labels: `path`, `track:f`, `track:a`, `track:p`, `track:u`, `track:r`,
  `track:t`, `track:i`, `track:d`, `claimed`, `maintainer-only` (created for later use; no item carries it
  today).
- One open issue per item, titled `Plan <N.N> — <name>`. Its body links the
  brief, lists dependencies as issue references and states the claim rule in
  one line.
- The Plan 1.1 issue is created already claimed: `claimed` label, klynicol
  assigned if GitHub allows it, otherwise named in a maintainer comment.
- **Claiming, claim requests, releasing, finishing and "free item"** follow
  salescompel's rules word for word, minus Discord:
  - Claim: comment `claiming`. The maintainer (`thomasmeadows`) confirms by
    adding `claimed` and assigning.
  - A `claiming` comment from someone else, without the label, is **claim
    requested** and blocks the item and its track like a claim. The first
    such comment wins.
  - A later `released` (claimant or maintainer) or `declined` (maintainer)
    comment cancels earlier `claiming` comments.
  - Finish: the pull request says `Closes #<issue>`.
  - Free: open, not claimed or claim requested, every needed item's issue
    closed, no other claimed or claim-requested item in its track
    (independent items exempt), and not `maintainer-only` unless the
    maintainer is asking.

### Agent session protocol (in `AGENTS.md`)

As in salescompel's `AGENTS.md`, with signxline's repository and items:

1. **At session start, unless the person already named a task,** run
   `gh issue list -R occupysaas/signxline --label path --state open --limit 50 --json number,title,labels,assignees,comments`,
   show each item as free, claimed (by whom), claim requested, blocked (by
   which issues) or maintainer-only, and ask which to work on, free items
   first. If the command fails, list the briefs, say claim status is
   unknown, and ask the person to check the issues.
2. **On the chosen item,** comment `claiming` (the maintainer's session also
   adds `claimed` and assigns), read the brief and the design sections it
   names, then run brainstorming → spec → plan → implementation.
3. **When the pull request merges or work stops,** update the issue
   (`released` if the person is not coming back), then ask what is next.

### Decision IDs

`docs/compat/decisions.md` numbers decisions in one sequence (D-0001…), so
parallel branches would both take the next number. Each item reserves a
block named after its plan number: plan N.M owns D-0NM0 to D-0NM9. Blocks
carry no ordering, so reserving is safe.

- 1.1 → D-0110–0119, 1.2 → D-0120–0129, … 4.6 → D-0460–0469.
- Plan 1.4's block is shared: 1.4a D-0140–0144, 1.4b D-0145–0149.
- The IDs design §16 already reserved stay where they are: D-0003 (tab
  default sizes) belongs to 1.4b, D-0004–0006 to 1.3.
- D-0001, D-0002 and D-0007–0009 are written.

`decisions.md` gets a short note stating the rule.

### Migration numbering

Plan 1.1 Task 3 defines the runner: migrations live in
`crates/signxline-store/migrations/{sqlite,postgres}/NNNN_<name>.sql`, are
applied in order, and the database records the highest version applied. A
migration merged later with a lower number would be skipped on any database
that already ran a higher one. So, unlike decision IDs, numbers must not be
reserved.

- **Rule:** a branch's migration takes its number when the branch merges:
  the next after `main`'s latest, the same number in both driver folders.
  Rename before merging.
- **Check:** `scripts/check-migrations.sh <base> <head>` fails, with
  `::error::` lines naming each file, when the head adds a file under either
  migrations folder whose four-digit prefix is at or below the highest
  prefix in that folder at the base. With no migrations folder yet, it
  passes.
- **Tests:** `scripts/check-migrations_test.sh` builds throwaway git
  repositories and covers: no migrations → pass; next number → pass; stale
  number → fail and name it; two new files, one stale → fail and name only
  the stale one; sqlite and postgres folders checked separately.
- **Workflow:** a new `.github/workflows/migrations.yml` runs the tests and
  the check on pull requests and on pushes to `main` (base = the previous
  commit), as a backstop for a pull request that went stale after its last
  check. It is not a required check at first.

## Order of work

One branch, `parallel-paths`, and one pull request.

1. The migration check, its tests and the workflow.
2. Labels and the 27 issues, created by the maintainer's session before
   the docs are written, so the briefs and the README carry real issue
   numbers. Their brief links resolve once the pull request merges.
3. Docs: the README, 27 briefs, `AGENTS.md`, CONTRIBUTING, the pointers
   and the `decisions.md` note.
4. Dry run: with no task named, the protocol's listing shows 1.4a and 4.1
   free, 1.1 claimed by klynicol, and everything else blocked with the right
   issue numbers.
5. Pull request to `main`.

## Left to the builder

- Brief wording, within the restating-only rule.
- Label colours.
- Exact `AGENTS.md` text, keeping the protocol steps above.

## Calls made in this design (check while reading)

- **1.3 needs 1.2 as well as 1.1.** The breakdown says "1.3 needs 1.1"; the
  design §17 order puts 1.3 after 1.2, and the envelope endpoints sit behind
  the OAuth access tokens 1.2 issues. I took the stricter reading.
- **The 1.4a/1.4b boundary** as described under Items, including putting the
  tab model in 1.4b and AcroForm reading and ID stamping in 1.4a.
- **One spec for all of Plan 1.4**, written by the 1.4a claimant.
- **Sub-projects 2–4 need all of sub-project 1** unless the breakdown says
  otherwise (roadmap §7 table). The exceptions I took from the breakdown:
  4.1 needs nothing; 4.4 needs only 2.2.
- **4.2 needs 1.6 as well as 1.4a.** The breakdown says 4.2 "needs only
  sub-project 1's PDF engine, so it can start early". Signing and flattening
  are built in 1.6, in the same crate, so starting 4.2 before 1.6 would have
  two people writing the flattening code. Loosen this if you want the
  desktop app to lead on flattening.
- **No separate "sub-project design" items for 2–4.** The first spec written
  in each sub-project settles its sub-project-level questions with you.
- **Desktop order** 4.1 → 4.2 → 4.3 → 4.5 → 4.6 is one app, one person at a
  time. 4.6 could be made independent if a second desktop contributor
  appears.
- **1.7 stays one item** in track A, although Connect and conversion are
  separate crates and could be split later if someone is waiting.
- **Nothing is maintainer-only.** salescompel reserves its release plans;
  here 1.8's harnesses are listed as good first contributions, so 1.8 is
  open. The label exists in case that changes.
- **No Discord step**, since signxline's docs name no channel.
- **Issues are created before the pull request merges**, so one pull request
  carries the issue numbers instead of a follow-up commit.
- **The migration check gets its own workflow** rather than a `dco` one,
  because signxline has no DCO check to sit beside.
