# Parallel Work Paths Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Split the remaining signxline roadmap (sub-projects 1–4) into 27
claimable items, each with a brief and a GitHub issue, and make agent
sessions start by listing what is free.

**Architecture:** Docs under `docs/paths/` hold the rules and one brief per
item. GitHub issues labelled `path` hold the live claim state. `AGENTS.md`
tells agents how to read that state. A shell check in CI stops migrations
merging out of order.

**Tech Stack:** Markdown, bash, git, `gh` CLI, GitHub Actions.

**Spec:** `docs/superpowers/specs/2026-11-15-signxline-parallel-paths-design.md`.
Read it first. Reference implementations, for wording and shape only:
`occupysaas/salescompel` (`docs/paths/`, `AGENTS.md`,
`scripts/check-migrations.sh`) and `occupysaas/zeroauthy` PR #13.

## Global Constraints

- Work on branch `parallel-paths`; one pull request to `main`.
- Every commit is signed off: `git commit -s` (CONTRIBUTING, DCO).
- Briefs restate the breakdown row and the design or roadmap text. They never
  add or remove scope; open questions go under "Decisions needed".
- Repository: `occupysaas/signxline`. Maintainer: GitHub user
  `thomasmeadows`. Plan 1.1 is claimed by `klynicol`.
- No Discord step anywhere.
- Claim keywords are exactly `claiming`, `released`, `declined`.
- Decision-ID rule: plan N.M owns D-0NM0 to D-0NM9; 1.4a D-0140–0144, 1.4b
  D-0145–0149; D-0003 belongs to 1.4b, D-0004–0006 to 1.3.
- Migration folders: `crates/signxline-store/migrations/sqlite/` and
  `crates/signxline-store/migrations/postgres/`; files are
  `NNNN_<name>.sql`.
- British spelling, as in the existing docs (licence, authorisation).
- No cargo test suites are needed for this plan; nothing here touches Rust.

## Review Focus

1. **A fork pull request whose base is not fetched.** The check must exit 2
   with a message naming the missing ref, not report "ok". (Task 1 test
   `missing-ref`.)
2. **A migration added to only one driver folder with a stale number.** Each
   folder is compared with its own base latest. (Task 1 test
   `stale-postgres-only`.)
3. **A push to `main` whose `before` SHA is all zeros or unreachable.** The
   workflow falls back to `HEAD~1`. (Task 1, workflow step; verified by
   reading, since it can't run locally.)
4. **`gh` missing or logged out at session start.** The protocol must fall
   back to listing briefs and say claim status is unknown. (Task 4; checked
   in Task 5's dry run by running the listing with `GH_TOKEN=invalid`.)
5. **A `claiming` comment on Plan 1.1 from someone else while it carries
   `claimed`.** The label wins; the listing shows "claimed by @klynicol".
   (Task 4 wording; Task 5 dry run reads the rule back against issue 1.1.)

## Items

This table is the single source for briefs, issues and the README. "SP1"
means item 1.8.

| Item | Slug | Title | Track | Needs | Sources to restate |
|---|---|---|---|---|---|
| 1.1 | `plan-1.1-foundation` | Foundation | f | — | breakdown §2; existing plan `2026-11-06-signxline-plan-1.1-foundation.md` |
| 1.2 | `plan-1.2-oauth-accounts` | OAuth and accounts | a | 1.1 | breakdown §2; design §2.1, §5 |
| 1.3 | `plan-1.3-contract-envelopes` | Contract and envelopes | a | 1.1, 1.2 | breakdown §2; design §2.2, §2.3, §4, §6, §7, §17 additions |
| 1.4a | `plan-1.4a-pdf-library` | PDF engine library | p | — | breakdown §2 row 1.4; design §3.2, §8; spec "Items" row |
| 1.4b | `plan-1.4b-pdf-server` | PDF engine in the server | p | 1.3, 1.4a | same, spec "Items" row |
| 1.5 | `plan-1.5-signing-experience` | Signing experience | u | 1.3, 1.4b | breakdown §2; design §9, §12; roadmap §9.1 budget |
| 1.6 | `plan-1.6-completion-evidence` | Completion and evidence | p | 1.4b, 1.5 | breakdown §2; design §10 |
| 1.7 | `plan-1.7-connect-conversion` | Connect and conversion | a | 1.3 | breakdown §2; design §7, §11 |
| 1.8 | `plan-1.8-conformance-release` | Conformance and release | r | 1.1–1.7 | breakdown §2; design §15.2 |
| 2.1 | `plan-2.1-templates-api` | Templates API | t | SP1 | breakdown §3; roadmap §7.2 |
| 2.2 | `plan-2.2-template-format` | Template format | t | SP1 | same |
| 2.3 | `plan-2.3-sending-console` | Sending console | t | SP1, 2.2 | same |
| 2.4 | `plan-2.4-responsive-signing` | Responsive signing | t | SP1, 2.2 | same |
| 2.5 | `plan-2.5-workflow-features` | Workflow features | t | SP1 | same |
| 2.6 | `plan-2.6-conformance` | Conformance (sub-project 2) | t | 2.1–2.5 | same |
| 3.1 | `plan-3.1-byo-oidc` | Bring-your-own OIDC | i | SP1 | breakdown §4; roadmap §7.3 |
| 3.2 | `plan-3.2-users-permissions` | Users and permissions | i | SP1 | same |
| 3.3 | `plan-3.3-brands-signing-groups` | Brands and signing groups | i | SP1 | same |
| 3.4 | `plan-3.4-sms-phone` | SMS and phone | i | SP1 | same |
| 3.5 | `plan-3.5-account-settings` | Account settings | i | SP1 | same |
| 3.6 | `plan-3.6-hosted-operations` | Hosted operations | i | SP1 | same; roadmap §9.1 "Hosted mode" |
| 4.1 | `plan-4.1-desktop-shell` | Desktop shell and packaging | d | — | breakdown §5, §7 outside dependencies; roadmap §7.4 |
| 4.2 | `plan-4.2-offline-fill-sign` | Offline fill and sign | d | 4.1, 1.4a, 1.6 | same |
| 4.3 | `plan-4.3-template-editor` | Template editor | d | 4.1, 2.2 | same |
| 4.4 | `plan-4.4-starter-library` | Starter library | d (independent) | 2.2 | same; roadmap §2.3 anti-goal on legal advice |
| 4.5 | `plan-4.5-import` | Import | d | 4.3 | same |
| 4.6 | `plan-4.6-server-connection` | Server connection | d | 4.1, SP1 | same |

Independent items: every track t and track i item, and 4.4.

---

### Task 1: Migration-order check

**Files:**
- Create: `scripts/check-migrations.sh` (executable)
- Create: `scripts/check-migrations_test.sh` (executable)
- Create: `.github/workflows/migrations.yml`

**Interfaces:**
- Produces: `scripts/check-migrations.sh <base> <head>`; exit 0 ok, 1 stale
  migration, 2 unknown ref. Tasks 3 and 4 name it in the docs.

- [ ] **Step 1: Write the failing tests.** `check-migrations_test.sh` builds
  a throwaway repository with `mktemp -d` (base commit holds
  `sqlite/0002_jobs.sql` and `postgres/0002_jobs.sql` under
  `crates/signxline-store/migrations/`), then runs one branch per case with a
  `run_case <name> <want-exit> <must-contain> <must-not-contain> -- <files>`
  helper, as salescompel's test does. It prints `ok <name>` or `FAIL <name>`
  and exits 1 if any case failed. Cases:

  | Name | Files added | Exit | Output must contain | Must not contain |
  |---|---|---|---|---|
  | `no-migration` | `docs/x.md` | 0 | `0 new migration(s)` | |
  | `next-number` | `sqlite/0003_a.sql`, `postgres/0003_a.sql` | 0 | `2 new migration(s)` | |
  | `stale-number` | `sqlite/0002_b.sql` | 1 | `0002_b.sql` | |
  | `one-stale-of-two` | `sqlite/0001_c.sql`, `sqlite/0003_d.sql` | 1 | `0001_c.sql` | `0003_d.sql` |
  | `stale-postgres-only` | `sqlite/0003_e.sql`, `postgres/0002_e.sql` | 1 | `postgres/0002_e.sql` | `sqlite/0003_e.sql` |
  | `missing-ref` | (run with base `nosuchref`) | 2 | `nosuchref` | |

  Add a seventh case in a second throwaway repository with no migrations
  folder at all: adding `sqlite/0001_foundation.sql` exits 0.

- [ ] **Step 2:** Run `bash scripts/check-migrations_test.sh`. Expected: FAIL
  (script missing).

- [ ] **Step 3: Implement `check-migrations.sh`.** Port salescompel's script.
  Differences: loop over the two migration folders, computing `latest` per
  folder from `git ls-tree -r --name-only "$base" -- "$dir/"` and comparing
  only files added in that folder; the error line is
  `::error file=<path>::migration <name> is numbered at or below the base branch latest (<NNNN>) in <folder>; renumber it to <NNNN+1> or higher`;
  the success line is `Migration order ok: <n> new migration(s).`; the
  failure summary points to `CONTRIBUTING.md, "Migration numbers"`.

- [ ] **Step 4:** Run `bash scripts/check-migrations_test.sh`. Expected: seven
  `ok` lines, exit 0. Then `scripts/check-migrations.sh main HEAD`. Expected:
  `Migration order ok: 0 new migration(s).`

- [ ] **Step 5: Add the workflow.** `migrations.yml`, name `migrations`, on
  `pull_request` and `push` to `main`, `permissions: contents: read`, one job
  on `ubuntu-latest`: checkout with `fetch-depth: 0`, run the tests, then the
  check with `BASE`/`HEAD` chosen exactly as in salescompel's
  `.github/workflows/dco.yml` `migrations` job, including the fallback to
  `HEAD~1` when `BASE` is not a reachable commit on a push.

- [ ] **Step 6: Commit**

```bash
git add scripts .github/workflows/migrations.yml
git commit -s -m "ci: check that new migrations are numbered above main's latest"
```

### Task 2: Labels and issues

Outward-facing: this creates labels and 27 issues on the public repository.
The maintainer approved it in the design ("Order of work", step 2).

**Files:**
- Create (not committed): a mapping file in the session scratch directory,
  `issues.tsv`, with one line per item: `<item>\t<issue number>`.

**Interfaces:**
- Produces: the item → issue number mapping, used by Tasks 3 and 5.

- [ ] **Step 1: Check nothing exists yet.**
  `gh issue list -R occupysaas/signxline --label path --state all` must
  print nothing (the label may not exist; that is also fine). If issues
  exist, stop and report.

- [ ] **Step 2: Create the labels** with `gh label create -R occupysaas/signxline`:

  | Name | Description | Colour |
  |---|---|---|
  | `path` | A claimable roadmap item (docs/paths) | `0e8a16` |
  | `claimed` | Claimed by a contributor; see assignee | `d93f0b` |
  | `maintainer-only` | Reserved for the maintainer | `000000` |
  | `track:f` | Track F: Foundation | `333333` |
  | `track:a` | Track A: API | `1d76db` |
  | `track:p` | Track P: PDF | `b60205` |
  | `track:u` | Track U: Signing UI | `fbca04` |
  | `track:r` | Track R: Release | `5319e7` |
  | `track:t` | Track T: Templates and console (independent items) | `0052cc` |
  | `track:i` | Track I: Accounts and identity (independent items) | `006b75` |
  | `track:d` | Track D: Desktop | `c5def5` |

- [ ] **Step 3: Create the 27 issues in table order**, title
  `Plan <item> — <Title>`, labels `path` and `track:<x>`, body
  `Brief and dependencies follow.` Record each number in `issues.tsv`.

- [ ] **Step 4: Set each body** with `gh issue edit --body-file`:

  ```markdown
  Brief: https://github.com/occupysaas/signxline/blob/main/docs/paths/<slug>.md

  Track: <letter> — <track name><" (independent)" if so>

  Needs:
  - Plan <item>: #<issue>
  (or "- Nothing; this can start now." / "- Plan 1.0: merged")

  To claim, comment `claiming` here. Rules: https://github.com/occupysaas/signxline/blob/main/docs/paths/README.md#claiming
  ```

  Ranges in the Needs column (1.1–1.7, 2.1–2.5) are expanded to one line per
  item. "SP1" becomes `Plan 1.8 (all of sub-project 1): #<issue>`.

- [ ] **Step 5: Record klynicol's claim on Plan 1.1.**

```bash
gh issue edit <1.1 issue> -R occupysaas/signxline --add-label claimed --add-assignee klynicol
gh issue comment <1.1 issue> -R occupysaas/signxline --body "Claimed by @klynicol, who landed Task 1 in #1 and is carrying Tasks 2–10."
```

- [ ] **Step 6: Verify.**
  `gh issue list -R occupysaas/signxline --label path --state open --limit 50 --json number,title,labels,assignees`
  shows 27 issues, each with exactly one `track:` label, and only the 1.1
  issue with `claimed` and an assignee.

### Task 3: Paths README and briefs

**Files:**
- Create: `docs/paths/README.md`
- Create: `docs/paths/<slug>.md` for each of the 27 items

**Interfaces:**
- Consumes: `issues.tsv` from Task 2.
- Produces: anchors `#claiming`, `#free-items`, `#decision-ids`,
  `#migrations` in the README, linked from Task 4's files.

- [ ] **Step 1: Write `docs/paths/README.md`** with these sections in order,
  modelled on salescompel's `docs/paths/README.md`:
  1. Intro: what the page is, links to the roadmap, breakdown and the spec.
  2. `## Free today`: 1.4a and 4.1 are free; 1.1 is claimed by klynicol;
     what opens next (spec, "Tracks", last paragraph); the live-status
     command.
  3. `## Tracks`: the spec's track table with all eight tracks, then one
     table of all 27 items: Item, Track, Needs, Brief link, Issue link.
  4. `## Claiming`: the spec's five rules (claim, claim requested blocks,
     latest comment counts, release, finish) plus the maintainer-only rule,
     worded as in salescompel minus Discord.
  5. `## Free items`: the four conditions, then the list of independent
     items.
  6. `## Decision IDs`: the rule from Global Constraints.
  7. `## Migrations`: the merge-time rule, both folders, the check's name,
     and "the check catches this" rather than a guarantee.
  8. `## Session protocol`: three numbered lines pointing to `AGENTS.md`.
  9. `## Later`: sub-project 5, restating roadmap §7.5 in two or three lines.

- [ ] **Step 2: Write the 27 briefs.** Each follows this shape, taken from
  salescompel's `plan-43-reports-dashboards.md`:

  ```markdown
  # Plan <item> — <Title>

  Issue: [#<n>](https://github.com/occupysaas/signxline/issues/<n>)

  ## Track and dependencies
  - **Track:** <letter> — <name>
  - **Needs:** <linked briefs, or "nothing">
  - **Sources:** <links to the breakdown row and design/roadmap sections>

  ## Scope
  Restated from <sources>. If anything here seems to need more, raise it
  under "Decisions needed" rather than widening the plan.
  - <one bullet per element of the breakdown row and listed sections>
  - *Done when:* <the acceptance line the sources give, if any>

  ## Out of scope
  ## Code areas
  ## Decisions needed
  ## Decision IDs
  ## How to start
  1. Claim the issue (see [Claiming](README.md#claiming)).
  2. Spec: `docs/superpowers/specs/YYYY-MM-DD-signxline-<slug>-design.md`
  3. Plan: `docs/superpowers/plans/YYYY-MM-DD-signxline-<slug>.md`
  4. Branch on your fork: `<slug>`. The pull request says `Closes #<n>`.
  ```

  Per-item requirements beyond the table:
  - **1.1:** Scope lists Tasks 2–10 by title; "How to start" is replaced by
    "In progress" naming the existing plan and klynicol's claim.
  - **1.4a:** Out of scope names everything in 1.4b. Code areas say
    `signxline-pdf` must not depend on another signxline crate (design
    §3.2). "How to start" says the spec covers all of Plan 1.4 and is named
    `…-signxline-plan-1.4-pdf-engine-design.md`. Decisions needed: the exact
    1.4a/1.4b boundary for the tab geometry types. Mention the spikes
    (`spikes/anchors`, `spikes/incremental`) as prior work.
  - **1.4b:** "How to start" says to write the plan from the Plan 1.4 spec,
    or write that spec if 1.4a's claimant has not. Decision IDs include
    D-0003.
  - **1.3:** Decision IDs include D-0004–0006. Decisions needed notes the
    spec's call that 1.3 waits for 1.2.
  - **1.5:** Scope carries the roadmap §9.1 budget (under 150 KB gzipped
    JS/CSS, interactive within 5 s on a Moto G-class profile with Fast-3G).
  - **1.6:** Scope notes D-0009 (ECDSA-only seal keys).
  - **Every 2.x, 3.x and 4.x brief:** a line under "How to start" that no
    sub-project design exists, so a full spec is required; "Decisions
    needed" lists the relevant open calls from roadmap §9 and §10 (for
    example front-end framework for 2.3, Tauri and the template JSON format
    for 4.x).
  - **4.1:** Decisions needed lists the outside dependencies from breakdown
    §7 (Apple Developer Program membership, Windows code-signing
    certificate).
  - **4.2:** Decisions needed notes the spec's call that it waits for 1.6,
    and that the maintainer may loosen it.
  - **4.4:** Scope carries the "not legal advice" requirement and the CC BY
    4.0 source rule.
  - **Every brief:** Out of scope ends with the clean-room line: sources are
    public documentation, the published specs and the MIT SDKs only; see
    `CLEAN_ROOM.md`.

- [ ] **Step 3: Verify links and coverage.**

```bash
ls docs/paths/plan-*.md | wc -l          # 27
grep -L '^Issue: \[#' docs/paths/plan-*.md   # prints nothing
grep -c 'issues/' docs/paths/README.md       # at least 27
```

  Then check every relative link in `docs/paths/` resolves to an existing
  file (a short shell loop over `](…)` targets that don't start with
  `http`).

- [ ] **Step 4: Commit**

```bash
git add docs/paths
git commit -s -m "docs: parallel work paths, with a brief per roadmap item"
```

### Task 4: Session protocol and pointers

**Files:**
- Modify: `AGENTS.md` (insert after the opening paragraph, before
  "## Long-running test suites"; existing sections unchanged)
- Modify: `CONTRIBUTING.md` ("Before you start" item 2; "How work is planned
  and built" first paragraph; "Workflow" steps; new "Migration numbers"
  subsection after "Workflow")
- Modify: `README.md` (Status)
- Modify: `docs/superpowers/specs/2026-11-06-signxline-roadmap-design.md`
  (one line at the top of §7)
- Modify: `docs/superpowers/specs/2026-11-06-signxline-breakdown-estimates.md`
  (one line at the top of §1)
- Modify: `docs/compat/decisions.md` (note after the existing reserved-IDs
  paragraph)

- [ ] **Step 1: `AGENTS.md`.** Add a paragraph naming the maintainer
  (`thomasmeadows`; the person is the maintainer when
  `gh api user --jq .login` prints that) and a `## Session protocol` section
  with three subsections, ported from salescompel's `AGENTS.md` lines 12–71
  with these changes: repository `occupysaas/signxline`; independent items
  are every `track:t` and `track:i` item and Plan 4.4; no Discord; the
  fallback lists `docs/paths/plan-*.md`. Keep the five statuses (free,
  claimed by, claim requested by, blocked by, maintainer-only) and the rule
  that a `claimed` label outranks any comment.

- [ ] **Step 2: `CONTRIBUTING.md`.**
  - "Agree on the work first" gains: roadmap items are claimed on their
    issue; see `docs/paths/README.md`.
  - Replace "Check them before starting, and pick up the next unfinished
    item rather than starting a new one." with: claim a free item listed in
    `docs/paths/README.md`; its brief says where the spec and plan go.
  - Workflow step 2 becomes "Claim the item or bug, then make your change";
    step 5 adds `Closes #<issue>`.
  - New `### Migration numbers`: the rule, the two folders, and how to run
    `scripts/check-migrations.sh upstream/main HEAD` locally.

- [ ] **Step 3: Pointers.** README Status gains "Who is working on what, and
  what is free to pick up: `docs/paths/README.md`." The roadmap and breakdown
  each gain one sentence pointing there. `decisions.md` gains the
  decision-ID rule in two sentences with a link to
  `docs/paths/README.md#decision-ids`.

- [ ] **Step 4: Verify.** `git diff --stat main` lists only the files named
  in Tasks 1, 3 and 4 plus the spec and this plan. `grep -n -i discord -r
  AGENTS.md CONTRIBUTING.md docs/paths` prints nothing.

- [ ] **Step 5: Commit**

```bash
git add AGENTS.md CONTRIBUTING.md README.md docs/superpowers/specs docs/superpowers/plans docs/compat/decisions.md
git commit -s -m "docs: agent session protocol and claim rules for parallel paths"
```

### Task 5: Dry run and pull request

- [ ] **Step 1: Dry run the protocol.** Following only the new `AGENTS.md`
  text, run its listing command and classify every item. Expected: 1.4a and
  4.1 free; 1.1 claimed by @klynicol; the other 24 blocked, each naming the
  right issue numbers (spot-check 1.3, 1.6, 2.3, 4.2 and 4.4 against the
  Items table). Fix the docs, not the expectation, if they disagree.

- [ ] **Step 2: Dry run the fallback.** Run the listing command with
  `GH_TOKEN=invalid`; confirm it fails and that the `AGENTS.md` fallback
  text tells the agent what to do.

- [ ] **Step 3: Run the check once more.**
  `bash scripts/check-migrations_test.sh && scripts/check-migrations.sh main HEAD`.

- [ ] **Step 4: Push and open the pull request** to `main`, using
  `.github/pull_request_template.md`. Summary: what the system is, that 27
  issues and 11 labels already exist, the dry-run result. Testing: the
  commands from Steps 1–3 and their output. Tick the clean-room boxes that
  apply (docs and CI only; no DocuSign material consulted).
