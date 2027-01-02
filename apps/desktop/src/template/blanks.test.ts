import { AllSelection, NodeSelection } from "prosemirror-state";
import { GapCursor } from "prosemirror-gapcursor";
import { CellSelection } from "prosemirror-tables";
import { undo } from "prosemirror-history";
import { expect, test } from "vitest";
import { blank, Editor, paragraph, text } from "../test/editor";
import { find } from "../test/template";
import { blankFromLabel, insertBlank } from "./blanks";
import type { FileNode } from "./format";
import { schema } from "./schema";

const variables = ["a", "b"].map((id) => ({ id, label: id, type: "text" as const }));
const create = (...content: FileNode[]) => new Editor(content, { variables });
const rule: FileNode = { type: "horizontalRule" };

test("a new blank is a required text whose ID comes from its label", () => {
  const { doc } = create(paragraph()).state;
  expect(blankFromLabel(doc, "Client’s name")).toEqual({
    id: "client_s_name",
    label: "Client’s name",
    type: "text",
    required: true,
  });
  expect(blankFromLabel(doc, "A").id).toBe("a_2");
  expect(blankFromLabel(doc, "Имя").id).toBe("blank");
  expect(blankFromLabel(doc, "constructor").id).toBe("constructor");
});

test("it is put in where the cursor is, as often as somebody wants", () => {
  const editor = create(paragraph(text("For .")));
  editor.select(5);
  expect(editor.run(insertBlank("a"))).toBe(true);
  expect(editor.run(insertBlank("a"))).toBe(true);
  editor.type("x");
  expect(editor.words).toBe("For [a][a]x.");
});

test("it takes the place of what is selected in one paragraph", () => {
  const editor = create(paragraph(text("For Jane Doe."), blank("b")));
  editor.select(5, 13);
  editor.run(insertBlank("a"));
  // What comes next doesn't replace it.
  editor.type("x");
  editor.run(insertBlank("b"));
  expect(editor.words).toBe("For [a]x[b].[b]");
  const { doc, tr } = editor.state;
  const at = find(doc, "variable")[2]?.at ?? 0;
  editor.dispatch(tr.setSelection(NodeSelection.create(doc, at)));
  editor.run(insertBlank("a"));
  editor.type("x");
  expect(editor.words).toBe("For [a]x[b].[a]x");
});

test("nothing of a selection over several paragraphs is deleted", () => {
  const editor = create(paragraph(text("one")), paragraph(text("two")));
  editor.select(2, 7);
  expect(editor.run(insertBlank("a"))).toBe(true);
  expect(editor.words).toBe("one\nt[a]wo");
  editor.type("x");
  expect(editor.words).toBe("one\nt[a]xwo");
});

test("nor when it was selected from the end", () => {
  const editor = create(paragraph(text("one")), paragraph(text("two")));
  editor.select(7, 2);
  editor.run(insertBlank("a"));
  editor.type("x");
  expect(editor.words).toBe("o[a]xne\ntwo");
});

test("between two blocks it gets a paragraph of its own", () => {
  const editor = create(rule, rule);
  const { doc, tr } = editor.state;
  editor.dispatch(tr.setSelection(new GapCursor(doc.resolve(1))));
  expect(editor.run(insertBlank("a"))).toBe(true);
  editor.type("x");
  expect(editor.state.doc.children.map(({ type }) => type.name)).toEqual([
    "horizontalRule",
    "paragraph",
    "horizontalRule",
  ]);
  expect(editor.words).toContain("[a]x");
});

test("it can't replace a selected block, cells or everything", () => {
  const cell = { type: "tableCell", content: [paragraph(text("cell"))] };
  const table = { type: "table", content: [{ type: "tableRow", content: [cell, cell] }] };
  const editor = create(rule, table, paragraph());
  const { doc } = editor.state;
  const [first, second] = find(doc, "tableCell");
  for (const selection of [
    NodeSelection.create(doc, 0),
    CellSelection.create(doc, first?.at ?? 0, second?.at ?? 0),
    new AllSelection(doc),
  ]) {
    editor.dispatch(editor.state.tr.setSelection(selection));
    expect(editor.run(insertBlank("a"))).toBe(false);
  }
});

test("only a blank that is there can be put in", () => {
  const editor = create(paragraph());
  editor.select(1);
  expect(editor.run(insertBlank("toString"))).toBe(false);
});

test("putting one in right after typing leaves the typing when undone", () => {
  const editor = create(paragraph());
  editor.select(1);
  editor.dispatch(editor.state.tr.addStoredMark(schema.marks.italic.create()));
  editor.type("x");
  editor.run(insertBlank("a"));
  editor.type("y");
  const marks = editor.state.doc.firstChild?.children.map((node) => node.marks.length);
  expect(marks).toEqual([1, 1, 1]);
  undo(editor.state, editor.dispatch);
  expect(editor.words).toBe("x[a]");
  undo(editor.state, editor.dispatch);
  expect(editor.words).toBe("x");
});
