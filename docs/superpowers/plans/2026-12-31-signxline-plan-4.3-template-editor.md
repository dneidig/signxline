# Plan 4.3 — Template Editor Implementation Plan

> **For whoever implements this:** work task by task, in order. Each task is one commit. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** someone writes a contract in the desktop app as in a word processor, puts in blanks and
signing spots, watches the finished pages beside it, and saves a `.sxl.json` file that
`signxline_templates::parse` accepts (spec §1).

**Architecture:** the page holds the editor (ProseMirror, with a schema written from the format).
The app (Rust) holds the newest content, the path and what is saved. Every parse and every page is
made in a fresh worker process, as for a PDF. The app itself never parses a template from outside
(spec §5). It only reads the titles and notices of the eight that are built into it.

**Tech stack:** as Plan 4.2, plus the crate `signxline-templates` by path and the npm packages of
spec §2.1 at the versions named there.

**Spec:** `docs/superpowers/specs/2026-12-31-signxline-plan-4.3-template-editor-design.md`. "§n"
below refers to it. It wins where this plan and it differ, except for the corrections below, which
this plan's commit makes in the spec too.

## Before starting

- **Open questions.** §9 has four. Work goes on with the assumed answers. The pull request lists
  those that are still open.
- **Corrections to the spec, made with this plan:**
  1. The protocol's version stays 1 (§5.2). The two requests only add to it. A worker of an older
     build ends without an answer to a request that it doesn't know, which is `crashed`, just as
     with another version. And after an update in place, a newer worker can still serve the older
     app.
  2. The start test gets a third run in a file of its own, `release/template-test.mjs` (§7). So
     nothing in `open-test.mjs` has to expect more starts than before.
  3. Number fields of the panel are text fields (`inputmode="numeric"`) (§4.7). In a field of the
     type `number`, the web view hides a text that is no number: the page would read an empty one
     and could neither keep nor show what was typed.
- **Existing tests that change.** Each needs the Director's yes before its task is committed. Every
  assertion named here stays an exact comparison:

  | Test | Change | Task |
  |---|---|---|
  | `release/notices.test.mjs`, `real_engine_texts_are_named` | The list gains `signxline-templates` | 1 |
  | `release/notices.test.mjs`, the test of the introduction | The line with the crates gains `signxline-templates`, and a line break, since `introduce` now wraps the names: `long_lists_of_names_are_wrapped` allows 70 characters | 1 |
  | `src/App.test.ts`, `has no switch in a build that doesn't update itself` | The list of buttons gains "New template…" and "Open template…" after "Open PDF…" | 10 |
  | `src/App.test.ts`, the helper `commands()` | It leaves out the call `template`, which the page makes at every start, as it does `document` and `seal_key` | 10 |

  `src/App.test.ts` also gets answers for the new calls in its mocked app, and
  `src-tauri/tests/security.rs` gets the arguments of the new commands and the new methods of
  `TestDialogs` (`pick_template` answers none there, so that the PDF stays open for the commands
  that need it). `src-tauri/tests/server.rs`, which came with Plan 4.6, has a stand-in for the
  dialogs of its own. It gets the two new methods too, each only `unreachable!()` (Tasks 3 and 4).
  None of this changes an assertion. Where anything else would have to change, the work
  stops and the Director is asked.
- **Time in CI.** CONTRIBUTING asks for less than 15 minutes per job. Three runs of `desktop.yml` on
  `main` (2a08c60a, edd3a3a1, aed3e833, all of 2026-12-31) took, in minutes:

  | Job | Linux | macOS | Windows |
  |---|---|---|---|
  | `checks` | 6 to 9 | | |
  | `unit` | 3 to 5 | 5 to 6 | 5 to 8 |
  | `package` | 10 to 13 | 18 to 23 | 13 to 20 |
  | `update` | 10 to 13 | 14 to 16 | 19 to 23 |

  So `package` and `update` are over it before this plan. The plan adds tests to `checks` and `unit`,
  the build of one more crate to all four (since Task 1), its own code and 14 npm packages to what
  `package` and `update` build, and one start of the app to `package`. CONTRIBUTING also says to
  split such a job, or to find out what makes it slow, *before* one adds to it. This plan does
  neither first, which departs from that rule: a split is a change in `.github/` that isn't part of
  this plan. The Director was asked before Task 2 and again before Task 3, and decided (2026-12-31)
  that the work goes on with all of this. The pull request says so in plain words, gives the times
  before and after, and offers the split, which is the maintainer's to decide. If `checks` or `unit`
  comes close to 15 minutes, the work stops and the Director is asked again.
- **On Linux:** as Plan 4.2. What only CI can show is the same too: the builds and the worker's
  limits on macOS and Windows.

## Global constraints

- `CLEAN_ROOM.md` applies. The npm packages are the 14 of §2.1 and no other. The only new crate by
  name is `signxline-templates`. The plan's first task records what it brings into the lock file.
- Outside `apps/desktop`, only these change: `.github/workflows/desktop.yml` (Task 1: three paths
  under `push`), the root `Makefile` (Task 13: one line in `desktop-start-test`), `README.md` and
  `docs/`. No change in `crates/`, `templates/`, `scripts/`, any `deny.toml` or
  `rust-toolchain.toml`.
- `#![forbid(unsafe_code)]` and the content policy stay as they are. New Rust files stand directly
  in `src-tauri/src`.
- No test or assertion is removed or relaxed. The table above is all that changes in existing ones.
- The page gets a file's name without its folder, and never a path.
- No log line or error report holds anything of a template, a value or a path. `Debug` of every type
  that holds one shows sizes only. The errors of the commands are `NameOnly`.
- All text for users is in `src/strings.ts`. A message of the crate (`Problem.text`) is shown as
  text, never as HTML. One more sentence comes from the worker in the same field: "The saved file
  would exceed 2 MiB.", for which the crate has none.
- What has an ID as its key is a `Map` in TypeScript (§6), never a plain object.
- The folders of the editor (`src/template/`, `clipboard/`, `panel/`, `preview/`, `problems/`)
  import nothing of Tauri; only `api.ts` does. No `<style scoped>`: a rule begins with the class of
  its component (`page_packages_are_listed` goes red otherwise).
- Clippy refuses what nobody calls yet. If a task names something whose first caller comes later, it
  and its tests move to the task of that caller.
- Files of the page are at most one folder below `src`: the `Makefile` looks for changes there only
  (`DESKTOP_PAGE_SOURCES`). Only `src/template/samples/`, which the tests use, is deeper.
- No test measures time. Tests that wait use generous limits, and Vitest's fake timers for the
  pauses of the page.
- Every commit is signed off. Before each, `make lint`, `make deny`, `make test`, `make
  desktop-lint`, `make desktop-test` and `make desktop-deny` pass.
- Tasks 1 to 5 touch `Cargo.toml`, the worker or the commands, Task 6 the npm packages, and Task 13
  the `Makefile` and the start test: the staged diff of each gets a risk review.
- A task that changes `Cargo.toml` or `package.json` lists in its commit message what the lock file
  gained, with versions and licences, and which packages become part of the app without a change
  there (`tokio-macros` in Task 5: the tests use it already). It runs `make
  desktop-notices` too.

## Review focus

1. **Lost work that nobody hears of:** the change numbers, the open fields, a page loaded again
   (Tasks 3, 4, 10, 11).
2. **Text lost by a paste or by reading** (Tasks 6, 9).
3. **A file written over** that the person didn't mean, or one that the format refuses (Task 4).
4. **A stranger's template in the app's own process** (Tasks 2 to 5).
5. **Undo that brings back a blank without its definition** (Task 7).

---

### Task 1: The crate and its licences

§6. Safety-critical: `Cargo.toml`, `Cargo.lock`, `.github/`, `notices.mjs`.

**Files:** modify `apps/desktop/src-tauri/Cargo.toml` and `Cargo.lock`, `release/notices.mjs`,
`release/notices.test.mjs`, `.github/workflows/desktop.yml`.

- `signxline-templates = { path = "../../../crates/signxline-templates" }`, with the four others.
- `OWN_ENGINE` gets the fifth name. `isEngine` doesn't change. `introduce` wraps the line with the
  names at 70 characters.
- Under `on.push.paths`: `crates/signxline-templates/**`, `templates/**`, `docs/template-format/**`.
  A pull request starts the file's checks as before.

**Steps**

- [ ] Add the dependency. Compare the lock file with the one before: list each crate that is new to
      it with its version and licence, for the commit message. Each must be in the root's
      `Cargo.lock` at the same version (`cargo update -p <crate> --precise` where it isn't).
- [ ] `make desktop-deny` and `make desktop-notices` pass with both `deny.toml` unchanged. If one
      doesn't, stop.
- [ ] Change the two assertions of the table above. All other tests of `notices.test.mjs` stay.
- [ ] Commit: `build(desktop): the template crate in the app`.

### Task 2: The worker's two requests

§5.2, §5.3. Safety-critical: the worker.

**Files:** create `src-tauri/src/template_requests.rs`, `template_problems.rs`; modify
`worker_protocol.rs`, `worker.rs`, `workers.rs`, `lib.rs`.

**Protocol**

- `Request::TemplateCheck`: one frame, the template's bytes.
- `Request::TemplatePreview { seconds: i64 }`: two frames, the template's bytes, then the values as
  a JSON object of strings. The values are a frame so that no `Debug` of a request can show one.
  `is_valid` asks that the time has a year from 1 to 9999, as for `Build`.
- `Reply::Template { title }`: one frame, the template as `to_json` writes it. The title is for the
  name that "Save as" proposes, so that the app doesn't have to parse the file.
- `Reply::Draft { pages: Vec<PageSize>, values: ProblemList }`: one frame, the PDF.
- `Reply::Problems(ProblemList)` and `Reply::Undrawable(Undrawable)`: no frame.
- `ProblemList { first: Vec<PlacedProblem>, more: usize }`, `PlacedProblem { place: Place, code:
  String, text: String }`, `Place`: `Pointer(String)`, `Variable(String)`, `None`.
- `Undrawable`: `Spot(String)`, `Character(char)`, `NoRoom`, `Pages`, `Writer`. The text of
  `RenderError::Pdf` is dropped. The sentences for these are the page's own.
- The page gets these types as serde writes them, without a second set of types. A `Place` is
  `{ "pointer": "/title" }`, `{ "variable": "name" }` or `"none"`. An `Undrawable` is
  `{ "spot": "sign_client" }`, `{ "character": "x" }`, `"no_room"`, `"pages"` or `"writer"`. A
  `ProblemList` is `{ "first": […], "more": 0 }`. `the_page_gets_these_forms` holds them fast.
- `answers`: `Template` answers a check, `Draft` and `Undrawable` a preview, `Problems` both.
- `is_sound`, since a template may have taken its worker over: at most 100 problems, and at least
  one in `Reply::Problems`; a place of at most 1,000 characters, which begins with `/` if it is a
  pointer, one of the crate's seven codes, a text of at most 1,000 characters, none with a control
  character or one of those for lines and directions that the crate refuses (U+2028 to U+202E,
  U+2066 to U+2069); a problem in `Draft.values` has the place `Variable`; one in `Reply::Problems`
  may have it if the request was a preview, and not if it was a check; `Draft` has 1 to 500 pages
  with finite sizes above 0, and a frame that begins like a PDF; the frame of `Template` is UTF-8 of
  at most 2 MiB, and its title has at most 200 characters and none of those either;
  `Undrawable::Spot` is an ID, and `Undrawable::Character` is none of those characters.
- `Deadline::Template` with 60 s, in `Deadlines`, `APP`, `all` and `of`.

**The worker**

- Check: `parse`, then `to_json`. If that is longer than the format's 2 MiB, though what was read
  wasn't, the answer is a problem without a place: such a file couldn't be opened again.
- Preview: `parse`; then up to six times `preview(&values)`. Each time, the values whose IDs are
  named are taken out and their problems kept, the first 100 in the list and the others counted. A
  problem with the code `limit`, whatever it names (`charge` names the blank at which the total was
  passed), one that names no given value, or a sixth try that fails, ends the request with
  `Problems`. Then `render_draft` with the bundled fonts, and the page sizes by `signxline-pdf`.
- `Place::new`: a string that begins with `/` is a pointer; in a value's problem the place is a
  variable's ID; an empty one is none. A pointer can hold a key of the file, which may be very long
  or have hidden characters. It is cut to its last parent that `is_sound` accepts, so that the
  person sees the problem and not `crashed`. The name of a value that isn't declared is cut too.

**Tests** (`template_requests.rs` and `worker_protocol.rs`; as processes, like those of 4.2)

- `each_starter_agreement_is_checked_and_drawn`, `the_empty_template_is_drawn`: each file of
  `templates/`, and the empty template of §3.
- `a_check_gives_the_file_back`: with `null` attributes and optional settings left out.
- `problems_have_their_places`: an unknown attribute, an undeclared variable, a duplicate key, an
  unknown key of a million characters, one with a control character.
- `a_result_over_the_limit_is_a_problem`: with a stand-in limit as a parameter of the function.
- `bad_values_are_left_out`: one bad date among good values draws the pages and is named; 150 bad
  values are all left out, with 100 listed and 50 counted; an undeclared ID is named.
- `a_bad_value_shows_the_default`: the draft's text has the default, read back with `lopdf`.
- `limits_passed_by_defaults_alone_are_problems`, `a_limit_passed_by_a_value_ends_the_preview` (also
  with a bad date beside it, which is listed too).
- `what_cannot_be_drawn_is_said`: a spot wider than its cell, a character that no font has, a
  template of more than 500 pages.
- `the_longest_draft_is_drawn`: 500 pages.
- `hostile_files_end_the_worker_only`: nesting of 100,000 arrays, 2 MiB of digits, bytes that aren't
  UTF-8. Each is one certain problem, and the next call works. Two long drafts were timed, in a
  release build on the developer's computer: 1.8 MB of letters with combining accents took 20 of the
  60 seconds, and 1.7 MB of plain text took 3. So a much slower computer can get `crashed` for the
  first. Neither had a table, a list, spots or many blanks in use. No draft with those was timed: a
  large table, many small paragraphs and 500 used blanks each passed a limit of the format and ended
  as problems. So a slower template than these two may exist. The deadline ends its worker, and the
  next call works.
- In `template_problems.rs`: `hidden_characters_are_not_plain`, `the_name_of_a_value_is_cut`,
  `the_page_gets_these_forms`, `every_kind_of_problem_is_known`.
- `replies_that_lie_are_refused`: each rule of `is_sound` broken once. `debug_shows_sizes_only`.
- `template_replies_answer_their_requests`: a table of its own, since one reply answers two requests
  here: both new requests with every reply, old and new, and every old request with the new replies.
  `a_reply_answers_its_own_request_only` goes by the place in its lists and stays as it is.
- A test in `tests/worker.rs` sends `template_check` to the real binary.

- [ ] Commit: `feat(desktop): the worker checks and draws templates`.

### Task 3: The open template, and its commands

§5.1, §5.4 (opening), §5.5, §5.6. Safety-critical: `commands.rs`.

**Files:** create `template.rs` (state), `template_commands.rs`, `starters.rs`; modify
`document.rs`, `dialogs.rs`, `commands.rs`, `lib.rs`, `build.rs`, `capabilities/main.json`,
`tests/security.rs`, `tests/server.rs`, `src/api.ts`, and a comment in
`save.rs` and in `seal_key.rs`.

**State.** `document.rs` keeps the one lock. Its `State` gets `template: Option<OpenTemplate>`
beside `open`. One function, `State::put(Thing)`, is the only place that opens either, and it clears
the other. It also clears `close_asked`, as opening a PDF does today: the wish was about the thing
before. `close` doesn't go through it: it empties both itself and answers the wish that it takes, as
today, or the app would never end after a "yes". `is_unsaved`, `may_close`, `hold`, `close` and
`ask_to_close` ask both.

`OpenTemplate` (in `template.rs`, without any I/O, so that its tests need none):

| Field | Meaning |
|---|---|
| `id: u32` | From a counter that `template()` and each opening raise, never reused. It is a counter of its own, not `opened` |
| `path: Option<PathBuf>`, `name: String` | The real path (links followed); the name for the page |
| `digest: Option<[u8; 32]>` | SHA-256 of the file as last read or written (Task 4) |
| `content: Arc<Vec<u8>>`, `content_change: u64`, `is_complete: bool` | The newest content |
| `highest: u64`, `saved: u64` | §5.1 |
| `lost_at: Option<u32>` | Set once `template()` has found changes missing: the number that it gave last |

- `is_unsaved()`: `highest > saved`. `is_missing()`: `highest > content_change || !is_complete`.
- `renew()` (for `template()`): takes a new `id`; if `is_missing()` or `lost_at` is set, sets
  `lost_at` to it, so that only a save which began after the last loading clears it; answers whether
  `lost_at` is set as "changes are missing".
- `changed(id, n, goes_on)`: refused if `id` isn't the current one. `highest = max(highest, n)`. An
  accepted one clears `close_asked` exactly if `goes_on` is true: the person went on working. The
  number alone doesn't say that, since the page also asks with it whether anything is unsaved.
- `keep(id, n, is_complete, content)` (Task 4): as `changed` with `goes_on: false`, and takes the
  content if `n >= content_change`. A preview runs by itself, so it says nothing about a wish.
- `saved(id, n, path, name, digest)` (Task 4): called with the ID that the save began with, which
  may be an older one of the same template. `saved = max(saved, n)`. It clears `lost_at` if `id >=
  lost_at`. That a save ends for the template that it began with is sure, because nothing can be
  opened or closed while `saving` is set.

No file handle is kept, unlike for a PDF: on Windows the file couldn't be replaced while one is
open. So `State::is_open_file` compares with a handle that it opens from the path. It does so under
the lock: since Plan 4.6, `with_open_files` and `write_checked` hold that one through the final
rename, and both ask this function. So neither the export of the seal key, nor a copy or a download,
is written over the open template. While a file is being checked, its handle is in `opening`, as a
PDF's is.

**Opening** (`open_template_file(path)`): `open_regular`, then at most 2 MiB + 1 byte is read; a
longer file is `TooLarge`. The digest (Task 4) is of the bytes read, the content is what
`template_check` answered. Like a PDF, it is put in only if nothing is held or unsaved by then.
`highest`, `saved` and `content_change` begin at 0.

**Answers and errors.** `OpenOutcome` gets `Problems { first, more }` (it is no longer `Copy`, and
`Debug` shows how many there are), the two fields of a `ProblemList` beside `kind`, with each place
in the form that Task 2 gives, and `api.ts` declares them so. The four outcomes of today stay the
texts that they are, `"opened"` and so on: many existing assertions compare them. Only the new one
is an object, by a small struct of its own in a variant with `#[serde(untagged)]`, which stands
last. With that, `open_dropped` keeps its types, and the tests of `arrivals.rs` stay. The errors of
opening are those of `DocumentError`. The commands that take a template's number answer `{ kind:
"noTemplate" }` as an outcome and not as an error: `assert_allowed` in `security.rs` calls every
command and expects an answer. `TemplateError`, tagged by `kind`, has `updating`, `tooLarge`,
`crashed`, `refused`.

The commands are registered as `commands::…`, which `capability_is_exactly_the_commands` asks for,
by `pub(crate) use crate::template_commands::*;` in `commands.rs`. Should Tauri's macro not find
them that way, they stand in `commands.rs` itself.

**Commands**

- `new_template(starter: Option<String>)`: a name of `STARTERS`, else `refused`. Without one, the
  empty template of §3. Neither goes through a worker, because both are our own. Neither has a path.
- `starters()`: for each its name, title and notice. They are read from the files with `serde_json`
  once. `include_str!` in `starters.rs` names the eight files.
- `open_template()`: `Dialogs::pick_template`, a file dialog for `json` and all files.
- `open_dropped(token)`: a name that ends in `.json`, in any case, is opened as a template.
- `template()`: `{ id, name, content, change, unsaved, missing }` or none.
- `template_changed(template, change, goesOn)`: whether it is unsaved. While an update is installed: raises
  `highest` and answers `updating`.
- `close_template(force)`: `Documents::close`, which serves both. `close_document` calls the same.

**Tests**

- On `OpenTemplate` alone: `a_change_makes_it_unsaved`, `an_old_id_is_refused`,
  `loaded_again_goes_on_from_the_highest`, `loaded_again_with_changes_missing` (also after a second loading). With `keep` and `saved`, in
  Task 4: the same after `keep`, and with a save that began before the first loading or between
  the two (`a_save_from_between_two_loadings_brings_nothing_back`); `older_content_is_not_kept`,
  `a_save_counts_for_its_number`, which also shows that an older save doesn't lower the number.
- On `Documents`, which has the wish: `only_going_on_drops_the_wish_to_end`: with `goesOn: true`, for a
  new number and for a known one, and for neither with `goesOn: false`. Task 4 shows that a
  save, and so `keep`, doesn't drop it (`a_save_keeps_the_wish_to_end`).
- `closing_a_template_ends_the_app_that_was_asked_to_end`: `close` with `force` answers the wish, once.
- `one_thing_is_open`: a PDF over a template and the other way round, each unsaved and saved.
- `opening_drops_the_wish_to_end`: with `new_template`, a template file and a PDF; closing the new
  one then doesn't end the app.
- `an_update_waits_for_a_template`, `a_change_during_an_update_counts`.
- `closing_the_window_asks_for_a_template`: with a change reported and no content sent.
- `files_are_opened_by_their_names`: `.JSON`, `.sxl.json`, a PDF called `x.json` (problems), a
  template called `x.txt` (as a PDF, damaged).
- `a_link_opens_its_file`, `a_pipe_is_not_opened`, `a_long_file_is_not_read_whole`.
- `starters_are_the_library`: the eight names are those of `templates/`, and each is accepted by
  `template_check`.
- `a_template_is_known_while_it_is_checked`, as a PDF is while it is opened.
- `nothing_is_written_over_a_template`: by the two ways to ask, that of the seal key's export and
  that of a copy or a download.
- `security.rs`: the three lists agree, and every new command is called there.

- [ ] Commit: `feat(desktop): templates can be opened, made and closed`.

### Task 4: Saving a template

§5.4, §5.5. Safety-critical: `save.rs`, `commands.rs`.

**Files:** create `template_save.rs`; modify `document.rs`, `template.rs`, `template_commands.rs`,
`commands.rs`, `save.rs` (`look_at`, `stage` and `Mode` are used from outside, and the
check for own files comes here), `seal_key.rs` (uses that check), `settings.rs`, `log.rs` and
`server/mod.rs` (each names its files), `dialogs.rs`, `lib.rs`, `build.rs`,
`capabilities/main.json`, `tests/security.rs`, `tests/server.rs`, `src/api.ts`. `sha2` is a
dependency of the app already.

`save_template(template, change, content, elsewhere, replace)`, in this order. A content over 16 MiB
is refused as `tooLarge` before it is kept; `highest` is raised all the same.

1. `keep(…, is_complete: true, …)`. Then: held → `updating`; another save → `saving`; else a guard
   sets `saving` until it is dropped.
2. A running preview is ended (Task 5; until then nothing).
3. `template_check` with the content of this call, never with the one that is kept: that can be a
   newer one by now. What it answers is what step 6 writes. With problems nothing is written and no
   dialog is shown.
4. **The target.** With a path and without `elsewhere`, the path. Else
   `Dialogs::template_target(proposed)`; none is `cancelled`. The proposal is the title that the
   worker answered, without control characters and `<>:"/\|?*`, without spaces and dots at both
   ends, at most 100 characters and 240 bytes, "template" if nothing is left, "_" in front of a name that Windows
   keeps (`CON`, `NUL`, `COM1` …), and `.sxl.json`. The answer's name is taken as it is.
5. **Checks of the target,** by `look_at`, which follows links: the app's own files → `ownFile`.
   These are the seal key's two, `settings.json`, `settings.json.bad`, `signxline.log`,
   `signxline.log.1`, and the connection's `connection.json`, `connection.json.bad`, `sent.json`,
   `server.lock` and damaged lists (`sent.json.….bad`), compared by file and, for those that don't exist, by place (`is_own_place`).
   Marked read-only → `readOnly`. If the target is the template's own path from step 4, without a
   dialog, and `replace` is false: gone → `gone`; its digest isn't ours → `changed`. The digest is
   read here, right before writing. For a target from the dialog neither is asked, since the dialog
   asked about it, or else the first save of a new template would always be `gone`. If the folder is gone too, the
   answer is `gone`, and `cantWrite` with `replace`. `replace` lifts only these two. A link that
   leads nowhere is `cantWrite`, since a save would replace the link.
6. `stage(target, bytes, Mode::Normal)`, then the checks of step 5 again, since writing can take
   long on a slow disk, and then the rename. If the name was free before and isn't now, that is
   `cantWrite`, since nobody was asked about the file. Then `saved(…)` with the real path, its name and
   the digest of what was written. An error is `cantWrite`, and nothing of the state changes.

The answer is `{ kind: "saved", name, unsaved, isJson }`, `cancelled`, `changed`, `gone`,
`readOnly`, or an error. `isJson` says whether the name ends in `.json` (§5.4).

**Tests:** `saved_bytes_are_the_workers`; `a_save_writes_its_own_content` (with a newer one kept);
`a_first_save_asks_once` (the dialog's stand-in is called once, for a name that is free and for one that is
taken, and the answer is `saved`; that the system's own dialog asks about a taken name is tried by
hand in Task 13); `problems_write_nothing`; `a_failed_write_keeps_the_file` (a folder without write permission); `a_changed_file_is_asked_about`,
`a_missing_file_is_asked_about`, and with `replace` both are written; `a_read_only_file_is_kept`;
`a_link_stays_a_link`; `a_link_that_leads_nowhere_stays`; `a_change_while_it_is_written_is_seen`;
`rights_are_kept` (Unix); `own_files_are_never_written` (each of them,
there and not there, by a link, by another spelling of the folder);
`changes_during_a_save_stay_unsaved`; `closing_waits_for_a_save`; `loaded_again_during_a_save` (it
counts, with an ID from before); `names_are_cleaned` (a table); `a_name_without_json_is_kept`.

- [ ] Commit: `feat(desktop): templates can be saved`.

### Task 5: The preview's commands

§5.2. Safety-critical: `workers.rs`, `commands.rs`.

**Files:** create `template_preview.rs`; modify `template_commands.rs`, `commands.rs`, `Cargo.toml`
(tokio's feature `macros`, for `select!`, which makes `tokio-macros` a crate of the app),
`lib.rs`, `build.rs`, `capabilities/main.json`,
`tests/security.rs`, `src/api.ts`.

- `Previews` is a part of `Documents`, since opening and closing drop the draft. It holds a
  `tokio::sync::watch::Sender<u64>` with the number of the newest one, and the last draft: its
  number, the template's ID, its PDF, its page sizes.
- `preview_template(template, change, complete, content, values)`, in this order, so that the content
  is kept whatever comes after it:
  1. `keep`. A content over 16 MiB is `tooLarge`, as for a save.
  2. While an update is installed, `updating`. Values that aren't allowed, `refused`. While a save
     runs, `superseded`.
  3. A number from `Previews::begin`, which ends each earlier one. The worker's call runs in
     `select!` against "a newer number". If that comes first, the call is dropped, which kills the
     worker, and the answer is `superseded`.
- `values` comes as `serde_json::Value` and is read by hand, since Tauri's own error would quote it.
  Not an object of strings, a value over 10,000 characters or more than 1 MiB together: `refused`.
- The answer: `{ kind: "drawn", preview, pages, values: { first, more } }`, `{ kind: "problems",
  first, more }`, `{ kind: "undrawable", reason }` with an `Undrawable` in the form that Task 2
  gives, `{ kind: "superseded" }` or `{ kind: "noTemplate" }`.
  The first `drawn` logs `template ready`, once per start: at the size in which the window begins,
  the preview isn't shown, so no page image is asked for.
- `preview_page(preview, page, width)`: as `page_image`, from the last draft, and in the same queue
  (`drawing`). For another number than the last one's, the answer is empty, which the page ignores.
  While an update is installed, it answers `updating`.
- Opening, closing and `template()` drop the draft.

**Tests:** `a_newer_preview_ends_the_running_one` (the worker's process is gone, the next one
answers); `a_waiting_preview_is_dropped`; `a_save_ends_a_preview`;
`the_content_is_kept_when_superseded` (by a newer one, and by a save),
`the_content_is_kept_when_the_worker_crashes`, `the_content_is_kept_when_values_are_refused`;
`no_preview_during_an_update` (both commands, and the content counts as unsaved);
`incomplete_content_is_marked`; `values_are_never_quoted` (each refusal's text);
`a_page_of_an_older_preview`; `template_ready_is_logged_once`; `loading_again_drops_the_draft`.

- [ ] Commit: `feat(desktop): the preview of a template`.

### Task 6: The schema, reading and writing

§4.1, §6, §7 (Schema, Both sides).

**Files:** `package.json` and `package-lock.json` (the eleven packages at the versions of §2.1);
create `src/template/schema.ts`, `format.ts` (types of the file), `read.ts`, `write.ts`, `same.ts`,
their tests, and `src/template/samples/*.json`; create `src-tauri/tests/template_samples.rs`.

- `schema.ts`: a node or mark for each row of the format's §3.1. Default `null` ("none") as §4.1
  lists. The root `doc` has the attributes `title`, `language`, `page`, `roles`, `variables`,
  `notice`, `sources`, `footer`. `toDOM` uses classes and `data-` attributes, never `style`. A cell
  is `isolating`, a list item `defining`. Table roles as `prosemirror-tables` asks for them.
  `hardBreak` is the `linebreakReplacement`.
- `read.ts`, `readTemplate(text): Node`: takes out `null`, `colspan` and `rowspan`, makes the root,
  runs `check()`, writes it back and compares by `same.ts`. Any difference throws `CannotRead`.
- `write.ts`, `writeTemplate(doc): string`: §4.1 and §4.5. Keys in the order of the format's
  example. What isn't set isn't written.
- `same.ts`, `isSame(a, b, options)`: §4.1's list. `options.columnWidths` counts a width in one cell
  of a column as one in all, for the random tests only.
- The samples: `every-node.json` (each node, mark and attribute), `empties.json`, `nulls.json`,
  `constructor.json`, and `written/*.json`: what the editor writes for each of them and for the
  empty template. The Vitest test compares its result with `written/`, the Rust test gives each file
  there to `parse`. The Vitest test never writes them; `UPDATE_SAMPLES=1` does.

**Steps**

- [ ] Install with `npm install --ignore-scripts --save-exact` outside the sandbox. The lock file
      gains the 14 packages of §2.1 and nothing else, each from registry.npmjs.org with its
      integrity hash. `make desktop-deny` passes with `npm-licences.mjs` unchanged. `make
      desktop-notices` sees only what the built page imports, which is none of them until Task 10. So
      a one-off `node` call, for which no file is added, gives `npmPackages` of `notices.mjs` one
      module of each of the 14. It reports no problem. The name, version and licence of
      each go into the commit message.
- [ ] **Tests:** each case of the row "Schema" in §7, by its name. `same.test.ts` has a table of
      pairs that must differ and one of pairs that must not. One test freezes `Object.prototype`,
      then loads the schema, reads `every-node.json`, runs a transaction and undoes it. It runs in a
      process of its own (a file of its own does that in Vitest).
- [ ] Commit: `feat(desktop): the editor's schema for templates`.

### Task 7: Blanks, spots, settings and undo

§2.3, §4.2, §4.3, §4.5, §4.7 (History).

**Files:** create `src/template/ids.ts`, `settings.ts`, `blanks.ts`, `spots.ts`, `typing.ts`,
`repair.ts`, `state.ts` and tests.

- `ids.ts`: `isId`, `idFrom(label)` (small letters without accents, `_` between words, a letter in
  front if needed, at most 64), `freeId(base, used)`, `labelFrom(id)`.
- `settings.ts`: one command for each root setting, by `setDocAttribute`. Commands on roles and
  variables: add, change, move, delete. Changing an ID changes its nodes in the same transaction;
  deleting one deletes its nodes in the same. `uses(doc, id)` counts for the question. A paragraph
  that is left empty stays.
- `typing.ts`: input rules for `{{id}}` and `{{kind: role}}`. The rule for a kind that needs a label
  dispatches nothing and calls `onNeedsLabel`.
- `spots.ts`: `insertSpot`, `signatureBlock(role)`.
- `repair.ts`: a plugin with `appendTransaction`: spots with a repeated ID get a new one, where the
  one that was there before keeps it (positions are mapped through the transactions). A pasted or
  repeated one is later in the document or not: both are tested.
- `state.ts`: `createState(doc)` with all plugins and `history({ depth: 500 })`; `oneStep(tr)`
  closes the history before and after (§4.6).

**Tests:** each point of §4.2 and §4.3 by name; undo of a deleted blank brings back its places and
its definition together, at the same place in the list; a renamed ID is one step; `constructor` as
the ID of a blank, a role and a spot; a spot copied before and behind its original; cut and paste
keeps the ID; the 500th step.

- [ ] Commit: `feat(desktop): blanks and signing spots in the editor`.

### Task 8: Text, lists and tables

§3 (toolbar), §4.1, §4.4, §4.5.

**Files:** create `src/template/commands.ts`, `lists.ts`, `tables.ts`, `keys.ts`, `random.test.ts`
and tests.

- `commands.ts`: headings 1 to 3, paragraph, the marks, alignment, rule, page break, `keepTogether`
  on and off, each with `isActive` and `canRun` for the toolbar. A command that the place forbids
  can't run, and never leaves something out.
- `lists.ts`: make, take away, indent, outdent (at most 6 deep), kind and start.
- `tables.ts`: insert, add and delete rows and columns (1 to 12), header cells, `setShares`,
  `clearShares`. A new column gets the rounded average of the others if they have shares.
- `keys.ts`: the usual keys, with Cmd on macOS. Tab moves between cells and indents in a list, and
  elsewhere leaves the editor.
- `random.test.ts`: 200 seeded runs of 60 commands, over the commands of Tasks 7 and 8. After each,
  the rules of §4.5 hold, and `write` and `read` agree. At the end, undoing everything gives the
  first document. The seed is in the message of a failure.

- [ ] Commit: `feat(desktop): lists and tables in the editor`.

### Task 9: Copying and pasting

§4.6, §1.2 (dropping).

**Files:** create in `src/clipboard/` `html.ts` (HTML → slice), `text.ts` (copy and paste as
plain text), `cells.ts` (the table of §4.6), `net.ts` (the two comparisons), `paste.ts` (the
plugin), and tests.

- `paste.ts` is before `tableEditing` in the list of plugins and handles every paste itself:
  `handlePaste` always returns `true`. While composing, ProseMirror returns before it calls that, so
  such a paste is prevented in `handleDOMEvents.paste`. It prevents `dragstart` and `drop`.
- The order: read the HTML, or the text if there is none or if it is pasted as plain text; count the
  cells before any is made; check the limits, the selection, and that the template has each blank and
  role that the slice names; make the slice; put it in as one step; compare; report.
- `Reason` has a kind for a missing blank and one for a missing role, each with the ID, for the
  message (§4.6).
- `PasteReport { refused?: Reason, lost: Map<Kind, number>, missingCharacters: number }`. The page
  makes the message. A refused paste dispatches nothing.
- The first comparison counts the characters of the parsed HTML less what §4.6 leaves out, the
  second the document before and after.
- What the editor copied itself is known by an attribute that `clipboardSerializer` writes, with the
  schema's own names. HTML from elsewhere that has this attribute goes through the same checks, so
  it can't bring in more than a paste from the editor.

**Tests:** each case of §4.6's table × with and without shares × at 12 columns; each case that the
row "Editing" in §7 names for pasting and copying, the selections that are refused among them (one
ends inside the second cell's text); `a_blank_from_another_file_is_refused` and
`a_role_from_another_file_is_refused`, each named and with nothing changed; and `net.test.ts`: a parser that drops a word, a rule or a
blank on purpose is caught.

- [ ] Commit: `feat(desktop): pasting into a template, with what it loses`.

### Task 10: The page: start, editor, saving

§3, §4.7, §5.1.

**Files:** create `src/template/session.ts`, `TemplateView.vue`, `EditorView.vue`,
`EditorToolbar.vue`, `nodeViews.ts` (blank, spot, page break, frame), `StarterDialog.vue`,
`LabelDialog.vue`, `TemplateNotice.vue`, and in `src/problems/` `hints.ts` (only the finder of text
that looks like `{{…}}`) and `Problems.vue` (only a plain list of the messages), and tests; modify
`App.vue`, `strings.ts`, `api.ts`, `App.test.ts`. Task 12 adds the places and the other hints.

Two texts in `strings.ts` say that a file wasn't written because it is that of the open PDF: those
for `isOriginal` of the seal key's export and of a download. Since Task 3 it can also be that of the
open template, so they say so. That of a copy stays: there, a PDF is open.

**`session.ts`** knows the change numbers and nothing of Vue or ProseMirror:

- `new Session(api, { id, change })`. `change()` raises the number. It calls `template_changed` at
  once if it is the first since `template()` answered or since content was sent. `sent()` gives the
  number for a preview or a save and makes the next change a first one.
- A change is reported with `goesOn: true`. `isUnsaved()` asks with the last number and `goesOn:
  false`. If that call fails, it counts as unsaved work, as `hasWork` does for a PDF. If it answers
  `noTemplate`, it counts as that too, because the page shows a template that the app doesn't have.
- `settled()`: every report has been answered. `isUnheard`: one failed. The next change after that
  is reported again, and a report or a save that is accepted with that number or a higher one ends
  it.
- `open(field)`, `close(field)`: count the open fields; each first input and each closing is a
  `change()`. `isComplete`: none is open.

**`App.vue`**

- `show()` asks for the document, then for the template. At the start it asks for both. If there is
  a template at the start, the page was loaded again: it says so, that values of the form aren't
  kept, and whether changes are missing.
- A wish to end the app that is given up (`dropWish`, `goOn`) is dropped by `template_changed` with
  the last number and `goesOn: true`, as by `set_values` for a PDF. For a template both make that call
  every time, and don't conclude from an accepted number (`lastAccepted`) that the app has forgotten
  the wish: a preview or a save can have brought that number, and they keep it. If the call fails,
  the wish stays noted, and nothing is closed or opened.
- Opening, closing, the notices and `beforeInstall` go through the same functions for both kinds:
  `hasWork`, `settled`, `closeNow`. Before each, the open fields are taken over (`takeOver()`), and
  one that isn't allowed counts as unsaved work.
- **The one exception is `closeAsked`.** There nothing is taken over and no change reported before
  the person has answered: that would make the app forget the wish (`close_asked`), and it would stay
  open after a "yes". `hasWork` asks with `isUnsaved()`, which keeps the wish, and so does a preview. An open field counts as work in `hasWork` instead. "Yes" closes with
  `force`. "No" takes the fields over and then goes the way of `goOn`. A report that was on its way
  when the wish came can still end it, as in 4.2, and the page then says that the template is closed.
- **A template that `readTemplate` can't read** (`CannotRead`, §4.1) is already open in the app by
  then. If nothing in it is unsaved, the page calls `close_template(false)` and says that the file
  can't be opened. If something is, as after the page was loaded again, it says so and offers "Save
  as…", which sends the content just as `template()` gave it, and closing, which asks.
- **Notice and sources** of a template that has any are shown by `TemplateNotice.vue` above the
  editor until dismissed (§3), after each opening and also for a starter agreement. Dismissing them
  is no change. `StarterDialog.vue` says that no lawyer has reviewed the agreements.
- **Save** and "Save as…" (Ctrl+S, Ctrl+Shift+S): take the fields over; stop at one that isn't
  allowed; ask once if text looks like `{{…}}`; wait for the reports; `save_template`; then by its
  answer: a question for `changed` and `gone`, "Save as…" for `readOnly`, the problems. Every answer
  is shown, also when the text has changed meanwhile, or nobody would hear that nothing was written.
  Its number only decides what counts as saved.
- **The lock:** while something is opened, closed or installed, the editor isn't editable, and panel
  and dialogs are `inert`.

**The editor:** `EditorView.vue` owns the ProseMirror view. Node views are plain DOM without
`style`. Blank and spot are `role="img"` with the names of §3. The toolbar is one tab stop
(`role="toolbar"`, arrow keys, Home, End).

**Tests:** `session.test.ts` has the cases of the row "Panel and views" in §7 that are about
numbers, and answers in another order than asked, a report that fails and the change after it, and
`nobody knows counts as unsaved` (a call that fails, and `noTemplate`);
`TemplateView.test.ts` the lock, each answer of a save, a save that fails while someone goes on
typing, the keys; `App.test.ts` a template over a PDF and the other way round, closing the window
with a change that is still being reported, a page loaded again, `beforeInstall`. The list of
buttons changes as the table above says. By name:

- With a stand-in for the panel that has an open field: `a yes ends the app with an open field`, `a no
  takes the open fields over`, and that no call with `goesOn: true` is made between the wish and the
  answer. Task 11 repeats them with the real panel.
- `a wish that was given up is dropped after a preview`: a wish is left after a failed save, the text
  changes, a preview is accepted, then "close". The app gets `goesOn: true` before it closes.
- `a template that can't be read is closed`, `unsaved content that can't be read can be saved`.
- `notice and sources stay until dismissed`, `dismissing is no change`, `the starters say that no
  lawyer has read them`.
- `a save asks about text in braces`, `problems of a save are listed`.

- [ ] `make desktop-notices` passes, and `THIRD-PARTY.txt` names all 14 packages: the page imports them
      from here on.
- [ ] Commit: `feat(desktop): the template editor's page`.

### Task 11: The side panel

§3, §4.2 to §4.4, §4.7 (open fields).

**Files:** create in `src/panel/` `SidePanel.vue`, `useOpenFields.ts`, `PanelField.vue`,
`Blanks.vue`, `Signers.vue`, `DocumentSettings.vue`, `Selected.vue` (blank, spot, list, table),
`rules.ts` and tests; modify `TemplateView.vue`, `strings.ts`, `App.test.ts`.

- `PanelField.vue` is the only text field of the panel. It listens to `input`, never to keys. At the
  first input it opens in `useOpenFields`. Enter (but not while composing) and `blur` take it over.
  A `blur` while the lock holds or a question is shown takes nothing over: `inert` and the dialog take
  the focus away, not the person. The field stays open, and `takeOver()` gets it later.
  The default of a `multiline` blank is a `<textarea>`, where Enter begins a new line; Escape gives
  the old value back.
- `useOpenFields.ts`: a `Map` from the field's place (kind, ID, setting) to its text and its
  problem. It belongs to `TemplateView`, so a field that isn't shown keeps its text. When a blank's
  ID changes, its fields move along. After each transaction, fields whose owner is gone close, and
  the page says so. `takeOver()` tries all, in the order in which they were opened, and answers
  those that aren't allowed.
- `rules.ts`: the rules of the format for each setting. A test gives good and bad values of each to
  the page's rule, and the same ones are in a sample file for the Rust test of Task 6, so that both
  sides agree.
- Tabs as `role="tablist"`; from 1100 px on beside the text, below that over it, closed by Escape
  and by its button, with the focus going back to where it was.

**Tests:** the row "Panel and views" in §7: input without a key (`input` events alone), several open
fields, one that isn't shown, one whose owner is deleted and undone, Escape, the same value, Enter,
leaving the field, a default of several lines, composing; `the question about ending takes no field
over`, with the focus in a field when the wish comes, and the "yes" and "no" of Task 10; a deletion that asks; shares; the four
tabs by keyboard.

- [ ] Commit: `feat(desktop): blanks, signers and settings beside the text`.

### Task 12: Preview, form, problems and hints

§3, §4.7 (values), §5.2, §5.3.

**Files:** create in `src/preview/` `usePreview.ts`, `Preview.vue`, `FillIn.vue`, in `src/problems/`
`places.ts`, `useProblems.ts`, and tests; modify `problems/Problems.vue` (a button for each place),
`problems/hints.ts` (the other hints, and the button that makes a blank or a spot),
`document/PageCanvas.vue` (the call for the image becomes a prop, with `pageImage` as its default;
an empty image is ignored; another draft is drawn in place of the old one, which stays until then),
`TemplateView.vue`, `strings.ts`.

- `usePreview.ts`: half a second after the last change of the text, a setting or a value, and also
  after a first input in an open field, whose content is then incomplete. It also asks once when a
  template is shown, without any change: after an opening, and after the page was loaded again. It
  sends only values of declared blanks. It ignores answers that aren't the newest. If the newest is
  `superseded` and no save runs, it asks again: two calls that differ only in values have the same
  change number, so the app can't tell if they overtook each other. After a save it asks again too.
  `crashed` says so and offers to try again; it doesn't try by itself.
- `FillIn.vue` says that its values are for the preview only and aren't saved. By type, `choice` as
  a list with an empty entry; the values in a `Map` that outlives a deleted blank; renaming copies.
  Its inputs are never open fields and call no `change()`. At most 10,000 characters each and 1 MiB
  of UTF-8 together with their IDs, which is how the app counts.
- `places.ts` reads `Place` and `Undrawable` in the forms of Task 2: pointer → position by child
  numbers, or → a panel's field; a spot's ID → its node; a character → its first place in the text,
  the settings, the values. The document that was sent is kept with the steps since, so positions
  are mapped.
- `hints.ts`: text like `{{…}}` with a button that makes it a blank or spot, an unused blank, a role
  without a signature.

**Tests:** a template that is only opened gets a preview, and so does one after the page was loaded
again; each kind of place, also for a text that was changed or deleted since; a problem in an open
field; `null` counts as nothing in a pointer's way (an empty paragraph that `write` made from a
heading has the same number); each hint; the pause with fake timers; that the preview runs while it
isn't shown; old pages stay greyed; the newest answer is `superseded`, with a save and
without one; `a preview keeps the wish to end`, with a pause that ends while the
question is shown.

- [ ] Commit: `feat(desktop): live preview, form and problems of a template`.

### Task 13: The start test and the documents

§7 (Built app, By hand), §8.

**Files:** create `apps/desktop/release/template-test.mjs` and its test; modify `open-test.mjs`
(what it waits for becomes a parameter of `openAtStart`, with today's as its default), the root
`Makefile` (a third line in `desktop-start-test`), `apps/desktop/README.md`, `README.md`,
`docs/compat/decisions.md` (D-0430 to D-0432), `docs/template-format/README.md` if it says that
there is no editor, `CHANGELOG.md` if it lists the desktop app.

- `template-test.mjs` starts the app once with a copy of `templates/mutual-nda.sxl.json` and waits
  for `template ready`, on Linux, Windows and macOS as `openAtStart` does. Its test has a stand-in
  app that logs the line, one that doesn't, and one that logs `document ready` instead.
- [ ] Build the package, run the three start tests, and try the app by hand as §7 says: typing, an
  input method, pasting from LibreOffice, Orca; and a first save over a name that is taken, where the
  system's dialog has to ask. Note what was tried and what wasn't, for the pull request.
- [ ] Go through "Done when" below and note for each point how it was shown.
- [ ] Commit: `docs(desktop): the template editor`.

## Done when

1. Each point of §1.1 is shown: 1 by hand in the built app without a network; 2 by Tasks 4 and 6; 3
   by Tasks 2 and 6, for every file; 4 by Tasks 2, 3 and 5.
2. Each failure of §1.3 has a test that names it: Tasks 6 and 9; Tasks 10 and 12; Task 12; Task 7.
3. All checks pass, and CI has run on the three systems. If it ran first in the pull request, that
   says so.
4. The pull request names the packages and crates with licence and reason, the changed tests, the
   open questions of §9, what was tried by hand, and that no job was split before this plan added to
   `package` and `update`, with their times before and after.
