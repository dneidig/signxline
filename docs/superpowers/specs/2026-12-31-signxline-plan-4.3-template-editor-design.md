# signxline — Plan 4.3 Design: Template Editor

- **Status:** Draft, for review
- **Date:** 2026-12-31
- **Covers:** Plan 4.3 ([#25](https://github.com/occupysaas/signxline/issues/25))
- **Parents:** [brief](../../paths/plan-4.3-template-editor.md),
  [breakdown](2026-11-06-signxline-breakdown-estimates.md) §5,
  [roadmap](2026-11-06-signxline-roadmap-design.md) §3.6 and §7.4, [Plan 2.2
  design](2026-12-26-signxline-plan-2.2-template-format-design.md) (the format), [Plan 4.2
  design](2026-12-27-signxline-plan-4.2-offline-fill-sign-design.md) (the app as it is), [Plan 4.4
  design](2026-12-30-signxline-plan-4.4-starter-library-design.md) (the starter agreements)

"The format" below means version 1 of the template format, as Plan 2.2 and `docs/template-format/`
describe it.

## 1. Purpose

Someone writes a contract in the desktop app as in a word processor, puts in blanks and places to
sign, watches the finished pages beside it, and saves a `.sxl.json` file. Nothing goes over the
network.

### 1.1 Done when

1. With the network switched off, someone can start an empty template, write text with headings,
   lists and a table, put in blanks and signing spots, see the pages in the live preview with values
   from a side form, and save the file.
2. `signxline_templates::parse` accepts every file that the app saves.
3. Every file in `templates/` and the example in `docs/template-format/` can be opened, and saving
   it unchanged gives a template that means the same.
4. A hostile template file, or one that is slow to lay out, ends at most a worker process. The app
   stays open and nothing written is lost.

### 1.2 Out of scope

- Changes to the format or to `crates/signxline-templates`. The brief takes the crate as a
  dependency.
- Making the filled contract from a template (a final PDF, or tabs), signing it, or sending it. The
  preview is a draft, marked as one. Plan 4.6 sends. Question 3.
- Import from Word or PDF (Plan 4.5). Pasting text is in scope (§4.6).
- Two files open at once, comments, tracked changes, working together on one file.
- Drag and drop inside the editor. Moving is cut and paste. On Windows the app's handler for dropped
  files (4.2 §7.3) turns it off in the page anyway. On Linux and macOS it would still work, and go
  past the rules for pasting (§4.6). So the editor prevents `dragstart` and `drop` on every system.
  Where the system allows it, so not on Windows, the panel's fields take dropped text as usual, and
  it counts as input (§4.7).
- Spelling checks. Whether each system's checker works without a network isn't known.
- The console. The editor's code imports nothing of Tauri outside `api.ts`, so that a later plan
  could move it.

### 1.3 What would make this a failure

- Something that the person wrote or pasted is missing from the file, and nobody said so.
- `{{client_name}}` is printed as those characters in a contract, unnoticed.
- The editor shows a state that can't be saved and doesn't say where the problem is.
- Undo brings back a blank without its definition.

## 2. Approaches

### 2.1 The editor library

| Approach | Trade-off |
|---|---|
| **A. ProseMirror directly (chosen)** | Its schema is written from the format's table, node by node, so the editor can't hold a node, a mark or an attribute that the format lacks. Eleven packages of ProseMirror and three small ones that they need, all MIT. We write the toolbar's commands and the four node views. |
| B. Tiptap 3 on ProseMirror | Ready-made extensions for headings, lists and tables. But each has attributes of its own that the format refuses or names differently, so nearly every one would be changed. It adds `@tiptap/core`, `@tiptap/pm`, a package for each extension and the Vue binding, on top of nearly the same ProseMirror packages. By default it puts a `<style>` element into the page, which the app's content policy refuses. |
| C. `contenteditable` by hand | No packages, and years of solved problems to solve again. |

The breakdown names "Tiptap/ProseMirror", and the format uses Tiptap's *names* so that an editor
needs next to no translation. With A that stays true: the names are the format's. Plan 2.2 leaves it
to this plan to check what Tiptap writes. With A there is nothing to check, because our own schema
says what is written. Question 1.

Versions looked at for this spec: `prosemirror-model` 1.26.0, `-state` 1.4.4, `-view` 1.46.0,
`-transform` 1.14.0, `-commands` 1.7.3, `-keymap` 1.2.3, `-history` 1.5.3, `-inputrules` 1.7.0,
`-schema-list` 1.6.1, `-tables` 1.8.5, `-gapcursor` 1.4.1, with `orderedmap` 2.1.1, `rope-sequence`
1.3.4 and `w3c-keyname` 2.2.8.

### 2.2 The preview

| Approach | Trade-off |
|---|---|
| **A. The real pages, drawn by `signxline-templates` in a worker (chosen)** | What the person sees is what a server prints: the same crate, bundled fonts and line breaks. It lags behind typing by a moment. The app has the bundled fonts only, while a server can add its own: a text in Chinese, for example, can be written and saved here, but not previewed (§5.3). |
| B. Pages built from HTML in the web view | At once, but the breaks, the fonts and the places of spots would differ from the PDF, on each system in another way. |

### 2.3 Where the settings live

| Approach | Trade-off |
|---|---|
| **A. In the editor's document, as attributes of its root (chosen)** | Title, page, roles and variables are changed by the same transactions as the text. So there is one history: undoing "delete this blank" brings back its definition and its places together. |
| B. A store beside the editor | Two histories that can disagree: exactly the failure of §1.3. |

ProseMirror has such steps (`setDocAttribute`), and its history undoes them. It never joins two of
them into one, though. So a text field of the panel changes the document when it is left or Enter is
pressed (with one exception, §4.7), not with each input. Until then, what was put in there counts as
an unsaved change all the same (§4.7). A choice, such as a checkbox or a list to pick from, changes
the document at once.

## 3. What the person sees

The window begins at 720 × 520 points, so nothing may need more.

- **Start:** beside "Open PDF…" there are "New template…" and "Open template…". "New template…"
  offers an empty one and the eight starter agreements of Plan 4.4, each with its title and its
  `notice`. It says that no lawyer has reviewed them, as `templates/README.md` does. The empty one
  has the title "Untitled template", the language `en-US`, Letter paper, no roles and one empty
  paragraph, so it is a valid file from the first moment.
- **Editor:** a toolbar, the text in one column as wide as the page's text, and a side panel. Page
  breaks and `keepTogether` are shown as labelled lines and frames. The column isn't divided into
  pages: that is what the preview is for.
- **Preview:** the pages, marked DRAFT by the crate.
- **Side panel** with four tabs:

| Tab | Holds |
|---|---|
| Fill in | The form for the blanks: one input for each variable, by its type, with its label, help and default. Its values go into the preview only. |
| Blanks | The variables: add, change, reorder, delete, put into the text |
| Signers | The roles, and for each its spots; put a spot into the text |
| Document | Title, language, paper, margin, font and size, page numbers, notice, sources |

- **Room:** from 1100 px width on, text, preview and panel stand side by side. Below that, a switch
  shows the text or the preview, and the panel opens over them.
- Selecting a blank or a spot in the text shows its settings above the tabs. So do the current list
  (kind of number, start) and table (rows, columns, widths, header cells).
- **Problems** are listed below the editor, each with a button that goes to its place (§5.3).
- **Notice and sources** of an opened file or starter agreement are shown until dismissed, since both are for the person
  who uses the template (Plan 2.2, D-0224).

Everything works from the keyboard. The toolbar is one tab stop with arrow keys, and a blank or spot
has a name for screen readers: "Blank: Client's name", "Signature: Client".

## 4. The editor

### 4.1 The schema

One node or mark for each row of the format's §3.1, with the same name, attributes and content
rules. In addition:

- The root's attributes hold everything of the file but `format`, `version` and `body`. They are
  written back into the envelope on saving.
- ProseMirror lets the *parent* decide which marks its content may have, so making a selection bold
  also marks a spot or a line break in it. The format refuses such marks. They mean nothing there,
  so they are left out when the content is written.
- `textAlign` is shown by a class and never by a `style` attribute. ProseMirror sets styles through
  the object model, which the content policy (`default-src 'self'`) allows, but a class doesn't
  depend on that. The policy doesn't change.
- **What isn't set** stays so. In the schema, the default of `textAlign`, `label`, `required`,
  `width`, `colwidth`, and of a list's `start` and `type` is "none". The format counts `null` there
  as absent, and reading does the same. Only what is set is written, and never a `null`. The editor
  shows what "none" means, for example that a spot is required unless it is a checkbox. The root's
  settings are kept in the same way: a margin that the file left out isn't written either, until
  somebody sets one.
- `colspan` and `rowspan`, which can only be 1, aren't read at all and never written. ProseMirror
  would keep a `null` there, count the table as empty and delete it.
- **An empty heading** is refused by the format, but it exists for a moment whenever someone begins
  one. It is written as an empty paragraph with the same alignment. In the editor it stays a
  heading.
- **Opening is checked.** ProseMirror's `Node.fromJSON` drops an attribute that the schema doesn't
  have, and doesn't look at the content rules, both without a word. So after reading, the page calls
  `check()`, writes the document back and compares the result with what the app gave it. They must
  mean the same. For that, these count as one:
  - `null` and left out, and `colspan` and `rowspan` of 1 and none;
  - empty `marks`, empty `attrs` (also once the values above are taken out) and an empty `content`
    of a paragraph, and none;
  - an empty `footer`, and none;
  - neighbouring pieces of text with the same marks, and a single one; marks in any order.

  Any other difference is a defect of ours. The app then says that it can't open the file, and never
  opens a part of it. Content that is unsaved, as after the page was loaded again, isn't dropped
  for that: it can be saved as it is.

### 4.2 Blanks

- Typing `{{client_name}}` puts in the blank with that ID. If there is none, it is made: a required
  text whose label is the ID in words ("Client name"), and the panel shows it.
- An ID that the format doesn't allow stays as text and becomes a hint (§5.3).
- The panel's "Add" asks for the label and makes the ID from it. A blank's ID can be changed; its
  places in the text change with it, in one step.
- Deleting a blank that is used asks first and says how often it is used. Its places are deleted
  with it, in one step.

### 4.3 Signing spots

- Typing `{{sign: client}}` puts in a spot, for each kind of the format. The part after the colon is
  a role's ID or else its name, in any case. For `text` and `checkbox`, which need a label, the
  dialog of the next point opens with kind and role filled in, and the typed text stays if it is
  cancelled. An unknown role leaves the text and becomes a hint.
- "Put into the text" in the panel asks for the kind and the role, and for the label where the
  format needs one. So no spot exists without them.
- A new spot gets the ID `sign_client`, then `sign_client_2`. It can be changed, since it becomes
  the tab's label.
- A pasted or repeated spot gets a new ID in the same step. The one that was there keeps its own.
  Cut and paste moves a spot with its ID.
- "Signature block" puts in a `keepTogether` with a signature, a name and a date for a role.
- Deleting a role with spots works as deleting a blank that is used.

### 4.4 Tables

`prosemirror-tables` does selecting, moving between cells, and adding and deleting rows and columns.
Merging and splitting cells isn't offered, since the format has neither. There are at most 12
columns.

Column widths are set as numbers in the panel, not by dragging. In the format they are weights: 1
and 2 split the width in thirds. So the panel calls them shares. The format wants one for every
column or for none, and dragging sets one at a time. The first change writes 1 for each of the other
columns. A column added later gets the average of the others, rounded. Widths are written in every
cell of their column, and one button takes them all away.

### 4.5 Changes that the editor makes by itself

After each transaction, spots that share an ID get different ones, and a document without a block
gets an empty paragraph. `prosemirror-tables` has a repair of its own (`fixTables`): it fills up
rows that are too short, and gives cells the width that others of their column have. The format
wants both, and it deletes only a table without cells, which reading rules out (§4.1). None of this
changes what an accepted file means: a width in one cell of a column already counts for all.

When the content is written, two more things change, and only these (§4.1): an empty heading becomes
an empty paragraph, and marks on spots and line breaks are left out. No text is lost with either.
The room that an empty paragraph takes can differ from the one that the heading had in the editor.

Everything else that the format forbids is a problem that the person sees (§5.3), never a silent
repair. Only a tab in pasted text becomes a space (§4.6).

### 4.6 Pasting

- **Copying:** as plain text, a blank is `{{client_name}}`, a spot is `{{sign: client}}` with its
  kind, and a line break is one. So a text copied into an email shows what is missing there.
- From the editor itself: blanks, spots and everything else are kept. A blank or a role that this
  template lacks, as from another file, is refused with a message that names it.
- From elsewhere: headings (levels 4 to 6 become 3), paragraphs, the three marks, alignment, lists,
  tables, rules. A merged cell becomes one cell with the content and empty ones beside or below it.
  The text of other elements stays, without their form.
- **Into a table:** our own handler comes before the one of `prosemirror-tables`, which cuts or
  repeats the pasted cells until they fit the selection, makes the table larger, and writes over the
  cells that are there, without a word. Ours takes only the *content* of pasted cells. Whether a
  cell of the table is a header, and how wide it is, stays.

  | Pasted | One or more cells are selected | The cursor is in a cell |
  |---|---|---|
  | One cell, or anything without cells | Replaces the content of one selected cell. With several, it is refused | Goes in at the cursor |
  | Several cells | Replace the selected ones if both have the same shape, else refused | Are laid from this cell on to the right and down, if every cell that they meet is empty, else refused |

  A cell is empty if it holds one empty paragraph and nothing else.

  In the last case the table gets the rows and columns that are missing, added as the toolbar adds
  them (§4.4), so a new column gets a width if the others have one. If it would get more than 12
  columns, the paste is refused. Each refusal says why and what to do, such as "select the cells
  that should be replaced", and changes nothing.

  Cells together with other blocks, as from a web page, count as "without cells": in a cell, their
  text goes in as paragraphs, one for each paragraph that they hold, and that is named.

  A paste is refused if one end of the selection is in a cell and the other isn't in the same cell,
  unless whole cells are selected. A selection of text or blocks that reaches over whole tables, as
  after "select all", is replaced like any other. Selected cells stay selected cells, also if they
  are all the cells of a table: the table above holds for them.
- **Too large:** if pasted cells would stay cells, they are refused with more than 12 columns, or
  with more than 20,000 cells (the format's limit for nodes) once merged ones are filled up. That is
  counted before anything is filled up, since a page can ask for a merged cell of any size. A paste
  that is refused for its cells is refused as a whole, with the blocks beside them. Where cells
  become paragraphs, as beside other blocks in a cell, or in a list item outside a table, neither
  limit is asked and no merged cell is filled up.
- **One step:** a paste is one step to undo. The history joins changes that follow each other within
  half a second, so it is closed before and after a paste (`closeHistory`). The same goes for
  changing an ID and for deleting something that is used.
- While an input method is composing a word, ProseMirror lets the web view paste by itself, past all
  rules here. So a paste is prevented then, with a message to finish the word first.
- Cells pasted outside a table become a table. Widths are kept only if they come from the editor and
  every column has one.
- In a cell or a list item a heading becomes a paragraph. A frame that keeps things together
  (`keepTogether`) is opened where it can't stand, and its content stays.
- What is lost beyond form is named after pasting, with undo at hand: pictures, form controls,
  embedded objects, page breaks and rules where they can't stand, and tables inside lists or tables
  (their text stays as paragraphs).
- **A net under these rules.** Two comparisons follow each paste, since ProseMirror drops what
  doesn't fit without a word, such as a rule pasted into a cell:
  1. What was read has all characters of the form that it was read from: of the HTML, after parsing
     and without `script`, `style`, `template` and what belongs to the head; or of the plain text,
     if there is no HTML or the person pastes as plain text. White space doesn't count, and neither
     does what a blank or a spot shows, since that is a node and not text.
  2. The document has what it had, less the selection, plus what was read. This is counted for
     characters, blanks, spots, page breaks and rules.

  A difference is named, with what is missing and how much.
- A tab in pasted text becomes a space, since the format allows none. That goes for HTML too, where
  a tab survives in `<pre>`, under `white-space: pre` and in what the editor itself copied. A line
  break in such an element becomes a line break of the format (`hardBreak`, the schema's
  `linebreakReplacement`), not a space. Other control characters, and those that change the
  direction of text, stay and are shown as problems.
- Pasted `{{…}}` text isn't turned into nodes. It becomes a hint (§5.3) with a button that does it.
- Nothing is fetched. ProseMirror reads the clipboard in a document that is never shown, and the
  content policy allows no source but the app.

### 4.7 History and open fields

Undo and redo, by button and by key, cover the text and all settings, 500 steps back. While a field
of the panel has the focus, the keys undo inside that field, as everywhere in the system.

The values of the "Fill in" tab aren't part of it: they are not in the file. They are kept for each
ID, also while no blank has it, so that undoing a deletion finds its value again. Changing a blank's
ID copies the value to the new one. Only values of declared blanks are sent to the preview. The
inputs of this tab are never open fields, and typing there is no change of the template. So closing
doesn't ask about them. The tab says that its values are for the preview only and aren't saved.

**An open field** is one whose text isn't in the document yet (§2.3).

- The first input in it is a change (§5.1). So the app knows of unsaved work before the field is
  left. Input is whatever changes the field's text, which is what its `input` event tells: a key,
  but also pasting by the menu or the middle button, dropped text, dictation or a picker for emoji.
  Numbers are typed into text fields too: in a field of the type `number`, the web view hides a text
  that is no number, and the page could neither keep nor show it.
- It is taken over by Enter, when it is left, and before saving, closing, opening something else and
  installing an update. When the person wants to end the app, it is taken over only after a "no" to
  the question. Losing the focus to a question or to the lock (§5.1) isn't leaving it. The default of a `multiline` blank is the exception, as the one setting that
  can hold line breaks: it has a field of several lines, where Enter begins a new line, and it is
  taken over in the other ways.
- If its text isn't allowed, it stays open with its message, and other changes go on. Then nothing
  is saved, and the message leads to the field. Closing and opening ask, as for any unsaved work.
- Several fields can be open. One keeps its text also while its settings or its tab aren't shown, as
  when something else is selected. One that isn't allowed is listed with the problems, and its
  button selects what it belongs to and shows the field with that text.
- Escape brings the old value back. If what the field belongs to is deleted, also by undo, it
  closes, and the page says that its text is gone.
- However it closes, that is a change too, also if the value is the same as before.
- The preview doesn't take it over. It runs after each pause in typing, so half an ID would rename a
  blank, and one word would become several steps to undo. The preview shows the document without the
  field, and its content is marked as *incomplete* (§5.1). So the app knows that something is
  missing.

## 5. The app's side

### 5.1 State

The app holds one open thing: a PDF (4.2) or a template. Opening either closes the other, after a
question if that is unsaved. A template's state is:

- its number, and its path if it has one;
- a digest of the file as last read or written;
- the newest content that the page sent, with the number of its last change and whether it is
  complete;
- the highest number that the app was told, and the one last saved;
- whether changes were lost when the page was loaded again.

The page gets the file's name without its folder and never the path.

**Changes** are numbered by the page: each change of the document, the first input in an open field,
and the closing of that field (§4.7). It tells the app at once of

- the first change after each answer of `template()`, so after an opening and also after the page
  was loaded again, and
- the first change after each content that it sent, with a preview or a save.

It doesn't wait for the answer to that preview or save. So a change made while a save runs is known
before the save ends, and closing the window can't slip in between.

**Content** is sent with the number of the page's last change. It is incomplete from the first input
in a field until that field is closed, whatever its text is meanwhile. A save always has a complete
one. `preview_template` and `save_template` keep the content and its number first, before anything
can be dropped or fail. Content with a lower number than the one that is there is not kept, since
calls can overtake each other. After an opening, the content is what was opened, with number 0.

From this and from what it was told, the app knows two things:

- **Unsaved:** the highest number is higher than the saved one. That one is the number of the save,
  and never goes down.
- **Changes are missing** in its content: the highest number is higher than the content's, or the
  content is incomplete.

Before saving, closing, opening something else and installing an update, the page waits for the
answers to its reports. If one failed, the work counts as unsaved, as in 4.2 (`isUnheard`).

**A page that is loaded again**, which 4.2 provides for, gets the newest content from `template()`,
and says so if changes are missing. That stays with the template: the next content that the page
sends doesn't bring the lost changes back, so every later answer of `template()` says it too, until
a save that began after the last loading has succeeded or the template is closed. A report that was
still on its way when the page was loaded again is refused (below). The app doesn't know of that one
change, and so can't name it.

The page goes on from the *highest number* that the app knows: its next change gets the one above.
If it began at 1 again, its new changes would be lower than the saved number and count as saved. And
if it went on from the content's number, a save could never reach the highest one, and the template
would stay unsaved. At most the changes since the last pause in typing are gone, what was in an open
field, and the values of the "Fill in" tab, which aren't part of the template. The page says that
values typed into "Fill in" aren't kept.

Each opening and each answer of `template()` gives the template a new number (its ID for the
commands), never one that was used before. A call with an older one is refused. So nothing that was
sent for the template before, or by the page before, and that arrives late, can count for this one.
A save that has begun still counts when it ends: its change number, path and digest are kept. The
page asks for `template()` only when it is loaded and after an opening. Whether the template is
unsaved, as before an update, it learns from `template_changed` with its last number. That call says
whether the person went on working (`goesOn`). Only then does the app forget that the person wanted
to end it. Asking alone, or a preview that runs by itself, must not have that effect, or the app would
stay open after "yes, end without saving".

`may_close()` is `false` while a template is unsaved or being saved, and an update waits then, as in
4.2 §8. As for documents, the app can't protect what is typed once an update is being installed,
because it then starts again. So the page does: from the click on "install" until that fails, the
editor, the panel and the dialogs take no input, and `beforeInstall` asks about an unsaved template
first. The same lock holds while something is being opened or closed. Calls that come all the same
are answered as §5.5 says, and a change reported then counts as unsaved.

Templates and values are never logged. Errors carry a kind, as in 4.2 §8 point 4.

### 5.2 The worker

A template can come from a stranger, and Plan 2.2 §6 asks for a process with limits. So the app
itself never parses one from outside. It reads only the titles and notices of the starter agreements
built into it (§5.6). The workers of 4.2 §5 get two more requests, with the same limits and a
deadline of 60 s each:

| Request | Gets | Answers |
|---|---|---|
| `template_check` | a template's bytes | the same template as `to_json` writes it, or its problems |
| `template_preview` | a template's bytes, values, a time | the draft's PDF, the number and size of its pages, and the problems of single values; or the template's problems; or why it can't be drawn |

`template_preview` first tries all values. If some don't fit their field, it reports them, leaves
them out and draws the rest, so that one half-typed date doesn't empty the preview. The blank then
shows its default or its label, and the form says so beside the wrong value. Each try removes all
that were listed, and the crate lists 100 at a time, so six tries are enough for 500 variables.
Limits are another matter: the form takes at most 10,000 characters for a value and 1 MiB together,
and a limit that is still passed, as by the defaults or by one value used very often, ends the
request with that problem.

The pages are then drawn by the existing `render` request, from the draft's PDF. The protocol's
version stays, since the two requests only add to it: a worker that doesn't know them ends without
an answer, as with another version. As for PDFs, there is one worker at a time.

- **Always:** the preview also runs while it isn't shown, as in a narrow window. It finds the
  problems (§5.3), and its content is what a page that is loaded again gets back.
- **Newest first:** a preview starts when nothing has changed for half a second. If a newer one is
  asked for, a waiting one is dropped and a running one is ended, by dropping its call, which kills
  the worker. Its command answers `superseded`, which the page ignores unless it was its newest.
  Saving ends a running preview too, and the page asks for it again afterwards.
- The old pages stay, greyed, until the new ones are there, or if there is a problem.

### 5.3 Problems and hints

A problem of the template has a JSON pointer, and one of a value has its variable's ID. A drawing
error has less: a spot that is too wide has its ID, a character that no font has is only named, and
"does not fit", "more than 500 pages" and a failure of the PDF writer have no place. So the worker's
answer says which kind of place it gives: `pointer`, `variable`, `spot`, `character` or none.

The page turns `/body/content/3/content/1` into a position in the text, since the editor's nodes
have the same order as the file's, and a pointer into the settings into the field of the panel. It
looks for a character in the text, the settings and the values. Problems belong to the content that
was sent, so their positions are carried through the changes made since. One whose text is gone
loses its button. One without a place gets a sentence with the likely causes: for "does not fit", a
list or a spot in a narrow table column, or wide margins. For a character, the message says that
this app only has its own fonts.

The panel's fields check their own rules as well (lengths, IDs, ranges), so that most problems never
arise. The worker decides.

**Hints** don't stop anybody: text that looks like `{{…}}`; a blank that isn't used; a role without
a signature. "Save" asks once when the first kind is there, because of §1.3.

### 5.4 Files

- **Open:** by the dialog (`.json`, or all files), by dropping, or by a path on the command line or
  from a second start. What arrives from outside goes through the token of 4.2 §7.3. A name ending
  in `.json`, in any case, is opened as a template, everything else as a PDF, as today. The app
  isn't registered for a file type: systems go by the last part of a name, which is `json`.
- **Limit:** the format's 2 MiB, checked before reading, and only regular files (4.2's
  `open_regular`).
- **Save** sends the content to `template_check` and writes the bytes that come back, so no file is
  written that the format refuses. If there are problems, nothing is written, and the old file
  stays.
- It writes beside the file and renames, as 4.2 does. Links are followed when a file is opened, so
  that the real file is replaced and the link stays. As in 4.2, the new file gets the permission
  bits of the old one, but not its owner, its group or its access list. For a file that is marked
  read-only, only "Save as" is offered. If the file has changed since the app read or wrote it, or
  is gone, the app asks whether to replace it or to save elsewhere.
- **Save as** proposes the title as the name, cleaned of characters that a system refuses, with
  `.sxl.json`. The name is used as the person leaves it: the dialog asked about that one, and adding
  an ending could replace a file that it didn't ask about (as `save.rs` does for a copy). If it
  doesn't end in `.json`, the app says that it can be opened again by the dialog only, not by
  dropping.
- **The app's own files** are never written over: the two of the seal key, by the check of 4.2
  (`is_own_file`), and also `settings.json`, its damaged copy, the two log files, and what the
  connection to a server (Plan 4.6) keeps. That holds for
  their places too when they don't exist, and for links that lead to them.
- Changes made while a save runs stay unsaved: a save counts for its own number only (§5.1).

### 5.5 Commands

Each is listed in `build.rs`, in `generate_handler!` and in the capability file, and has a wrapper
in `api.ts`.

`template` is the number that `template()` gave last. Commands that take it can also answer
`noTemplate`. While an update is being installed, every command that opens, changes, draws or saves
answers `updating`; `template()`, `starters()` and `close_template` work as always. Every command
that uses a worker (`open_template`, `open_dropped`, `preview_template`, `preview_page`,
`save_template`) can also answer `crashed`, which includes a worker that was ended at its deadline.

| Command | Does | Answers |
|---|---|---|
| `new_template(starter?)` | Opens an empty template or a starter agreement, without a path. It counts as unsaved from the first change on | opened; unsaved, if the open thing is |
| `starters()` | Lists the starter agreements | name, title and notice of each |
| `open_template()` | Shows the open dialog and opens the file chosen | opened, cancelled, unsaved; problems; unreadable, too large |
| `open_dropped(token)` | As today, and now also for templates | as today, and problems |
| `template()` | Gives the open template to the page, under a new number (§5.1) | number, name, content, the highest change number, unsaved or not, whether changes are missing; none, if none is open |
| `template_changed(template, change, goesOn)` | Tells the number of the page's last change, and whether the person went on working (§5.1) | unsaved or not |
| `preview_template(template, change, complete, content, values)` | §5.2 | the preview's number and its pages, with the problems of single values; or the template's problems; or why it can't be drawn; or `superseded` |
| `preview_page(preview, page, width)` | Draws a page, as `page_image` does | a PNG; nothing, for an older draft |
| `save_template(template, change, content, elsewhere, replace)` | §5.4 | saved, with the name; cancelled; problems; the file has changed, or is gone; it is read-only; it is one of the app's own; a save is running; it can't be written |
| `close_template(force)` | Closes, as `close_document` does: it ends the app if the person wanted that, and otherwise forgets that wish | closed; unsaved, without `force`; saving, also with it |

### 5.6 The starter agreements

Plan 4.4 leaves open how the editor gets its files. They are built into the app (`include_str!` from
`templates/`), about 100 KB. They need no installer entry, can't be changed by another program, and
work without a network. `notices.mjs` needs nothing for them: they are our own, under Apache-2.0.
Opening one gives a new template without a path, so nobody can write over it.

## 6. Dependencies

| What | Why | Licence |
|---|---|---|
| The eleven `prosemirror-*` packages of §2.1, and the three that they need | The editor | MIT |
| `signxline-templates`, by path | Reading, checking and drawing templates, in the worker | Apache-2.0 |

The plan records the crates that `signxline-templates` brings into the app's lock file with their
licences. They are in the server's already. `make desktop-deny` has to pass with `deny.toml`
unchanged.

Two places outside the editor's own code know the engine's crates by name and need the fifth:

- `apps/desktop/release/notices.mjs`: `OWN_ENGINE`, the crates of this repository that the licence
  check accepts without crates.io;
- `.github/workflows/desktop.yml`: the `push` paths, `crates/signxline-templates/**`,
  `templates/**`, and `docs/template-format/**`, whose schema is built into the crate.

The app's `Object.prototype` is frozen (`freezePrototype`). An assignment to a name that it has then
fails on many objects. In the packages read so far (`-model`, `-view`, `-transform`, `-history`,
`-tables`) no assignment was found that would. `-transform` does set `__proto__` and `constructor`
for its error class, but both work: the first is a setter, and the second finds the one of
`Error.prototype`, which isn't frozen. A test loads the editor with `Object.prototype` frozen. Our
own code keeps whatever has an ID as its key in a `Map`: `constructor` is a valid ID, and on a plain
object it would find a function, or fail to be set.

## 7. Tests

| Kind | What |
|---|---|
| Schema (Vitest) | Every file of `templates/`, the example, and a file with every node, mark and attribute goes through the editor and comes back with the same meaning, by the comparison of §4.1. That one is tested too: it finds each kind of difference, such as an attribute, a node, a mark or a setting that is missing or changed. A document with an attribute or a node that the schema doesn't know isn't opened. One file has empty `marks`, `attrs`, `content` and `footer` wherever the format allows them, and opens. One file has `null` in every optional attribute, and is edited inside its table: what isn't set isn't written, for `required` with each kind of spot. Blanks, a role and a spot called `constructor`. Marks on spots and line breaks aren't written. |
| Editing (Vitest) | On the editor's state, without a browser: each command, typed `{{…}}`, new IDs for copied spots, deleting a used blank or role and undoing it, table widths, pasted HTML from a word processor made for the test, and what each paste says is lost. Each case of the table in §4.6, with and without widths and at 12 columns; a refused paste changes nothing. Cells beside other blocks, a selection across the edge of a table, 13 columns outside a table, a merged cell of enormous size, a paste while composing. A blank or a role from another file, which this template lacks, is refused by name. 13 columns beside other blocks: refused outside a cell, paragraphs in one. Everything selected, with a table in it, is replaced; a cell with an aligned empty paragraph is empty; one with two empty paragraphs, with a line break or with a list whose item is empty isn't. All cells of a table selected and a paragraph pasted, and a selection from one cell into the next, are refused. Line breaks in `<pre>` and under `pre-wrap` stay line breaks. Tabs in plain text, in `<pre>` and in the editor's own HTML. Copied as plain text, a blank, each kind of spot and a line break read as §4.6 says. A page break and a rule pasted into a cell are named, and blanks copied inside the editor give no false message. Undoing a paste right after typing leaves the typing. `dragstart` and `drop` are prevented. |
| Random edits (Vitest) | Seeded random commands on random documents. After each, the content keeps the rules that §4.5 names. Undoing everything, within the history's depth, gives the first document, by the comparison of §4.1, in which here a width in one cell of a column and in all of them are one. |
| Both sides | The page's tests compare what the editor writes with files in a shared folder. A Rust test gives the same files to `parse`. So neither side can drift alone. |
| Worker (Rust) | Both requests as processes, on good, refused and hostile files; values that break their rules, more than 100 of them, and with a default; limits passed by defaults alone; the empty template and each starter agreement; a preview that is ended for a newer one, followed by one that works |
| App (Rust) | Opening either kind over the other, saving over a changed file, a failed save that leaves the old file, a change before, during and after a save, and closing at each of these moments; a page that is loaded again after a save, changes something and closes, which must ask; one that is loaded again while changes are missing, says so, and is saved after a save; one that is loaded again with changes missing, sends a preview and is loaded once more, which still says so, also if a save that began before the loading, or between two loadings that each lost something, has ended meanwhile; the same with a field that was open and refused while the text went on; Escape and a save, after which nothing is unsaved; content that arrives late, calls of the page before, and calls for the template before after another was opened; a save that ends after the page was loaded again; an update; links, read-only files and the app's own files; the commands' three lists |
| Panel and views (Vitest) | An open field: its first input is reported, also when no key was pressed (text pasted by the menu, dropped text), and saving, closing, opening and an update take it over or, if it isn't allowed, stop or ask; a preview leaves it open and sends its content as incomplete. Enter and leaving the field each take it over in one step; in the default of a `multiline` blank Enter makes a new line, and a default with line breaks comes back unchanged. One that isn't allowed stays open while the text is changed; with another thing selected, a save is refused and leads back to it with its text. Text typed and deleted again in a field still counts as incomplete. A page that is loaded again reports its first change at once, with the number above the highest one, before it has sent any content, and says that values of the form aren't kept. Typing in the form reports no change. Escape, the same value and a deleted blank each close it as a change. The first change after each content is reported. The lock while something is opened, closed or installed; answers that come in another order than asked; each input kind, problems that lead to their place, keyboard use of the toolbar |
| Built app | A start test of its own, beside the one for a PDF, opens a starter agreement given as a path and waits until its first preview is drawn, on the systems where that one opens a PDF at the start |
| By hand | Typing, input methods, pasting from a real word processor, and a screen reader, on Linux; the pull request says what was and wasn't tried |

`happy-dom` can't show how a web view edits text, so typing is tested by hand only. Whether
alignment and bold survive a paste from a word processor under the content policy can differ between
the three web views. On macOS and Windows nobody has tried it when this lands, and the pull request
says so. No test measures time.

## 8. Order of work

1. The worker's two requests, and the crate in the app
2. The template's state, files and commands
3. The schema, reading and writing, with the shared files
4. Blanks and spots: typing, IDs, deleting, undo
5. Tables, lists, pasting
6. The page: toolbar, panel, views, start screen
7. The preview, the form, problems and hints
8. The start test, the README, decisions, the changelog if servers or their users are affected (they
   aren't expected to be)

One pull request, `Closes #25`.

## 9. Questions for the maintainer

The plan assumes the first answer in each.

1. **ProseMirror without Tiptap** (§2.1)? *Assumed: yes.* If no: the schema and commands move into
   Tiptap extensions; the rest of this design stays.
2. **The starter agreements in the app** (§5.6)? *Assumed: yes*, since 4.4 leaves it to 4.3. If no:
   "New template" starts empty, and the files are opened by hand.
3. **Should the app also make the final PDF of a filled template**, to be signed in the app (4.2)?
   *Assumed: not in this plan.* The brief asks for a preview. The parts would be there: `fill`,
   `render` and the document view.
4. **`signxline-templates` in `OWN_ENGINE` and in the paths of `desktop.yml`** (§6)? *Assumed: yes*,
   as the review of Plan 4.2 asked for the other four crates.

## 10. Decisions

| | Decision | Why |
|---|---|---|
| D-0430 | ProseMirror directly, with a schema written from the format | §2.1: no node, mark or attribute that the format lacks. The rules that a schema can't say, the worker checks |
| D-0431 | The preview is the crate's own draft, drawn in a worker | §2.2: the same pages as the server's, and a stranger's template never reaches the app's process |
| D-0432 | What a paste loses is named, and what the format forbids is shown, not repaired. Two exceptions when writing: an empty heading becomes an empty paragraph, and marks on spots and line breaks are left out | A signer must see all that the author wrote (D-0221) |

## 11. Sources

No DocuSign source was used. The design follows the documents above, the code of this repository,
and the published packages named in §2.1.
