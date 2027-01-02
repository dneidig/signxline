import { undo } from "prosemirror-history";
import { Selection } from "prosemirror-state";
import { expect, test } from "vitest";
import { blank, Editor, paragraph, spot, text } from "../test/editor";
import { find } from "../test/template";
import type { FileNode } from "./format";
import { schema } from "./schema";
import { change } from "./settings";
import { changeSpot, insertSpot, signatureBlock } from "./spots";
import { writeTemplate } from "./write";

const roles = [
  { id: "client", name: "Client Ltd." },
  { id: "constructor", name: "constructor" },
];
const create = (...content: FileNode[]) => new Editor(content, { roles });
const spots = ({ state }: Editor) => find(state.doc, "spot");

test("a spot is put in with an ID of its own", () => {
  const editor = create(paragraph(text("By ")));
  editor.select(4);
  expect(editor.run(insertSpot({ kind: "sign", role: "client" }))).toBe(true);
  expect(editor.run(insertSpot({ kind: "sign", role: "client" }))).toBe(true);
  expect(editor.run(insertSpot({ kind: "sign", role: "constructor" }))).toBe(true);
  expect(editor.words).toBe("By <sign_client><sign_client_2><sign_constructor>");
});

test("no spot without the role or the label that it needs", () => {
  const editor = create(paragraph());
  editor.select(1);
  expect(editor.run(insertSpot({ kind: "sign", role: "toString" }))).toBe(false);
  for (const kind of ["text", "checkbox"] as const) {
    expect(editor.run(insertSpot({ kind, role: "client" }))).toBe(false);
    expect(editor.run(insertSpot({ kind, role: "client", label: "" }))).toBe(false);
    expect(editor.run(insertSpot({ kind, role: "client", label: "VAT ID" }))).toBe(true);
  }
  expect(spots(editor).map(({ node }) => node.attrs.label as unknown)).toEqual(["VAT ID", "VAT ID"]);
});

test("a spot has no marks, but the text after it goes on with them", () => {
  const editor = create(paragraph());
  editor.select(1);
  editor.dispatch(editor.state.tr.addStoredMark(schema.marks.bold.create()));
  editor.type("a");
  editor.run(insertSpot({ kind: "sign", role: "client" }));
  editor.type("b");
  const marks = editor.state.doc.firstChild?.children.map((node) => node.marks.length);
  expect(marks).toEqual([1, 0, 1]);
});

test("the longest ID of a role still gives allowed IDs", () => {
  const id = "a".repeat(64);
  const editor = new Editor([paragraph()], { roles: [{ id, name: "A" }] });
  editor.select(1);
  editor.run(insertSpot({ kind: "sign", role: id }));
  editor.run(insertSpot({ kind: "sign", role: id }));
  const ids = spots(editor).map(({ node }) => node.attrs.id as unknown);
  expect(ids).toEqual([`sign_${"a".repeat(59)}`, `sign_${"a".repeat(57)}_2`]);
});

test("the settings of a spot are changed in one step", () => {
  const editor = create(paragraph(text("a"), spot("s", "client", "title"), spot("t")));
  const before = writeTemplate(editor.state.doc);
  const changed = { id: "z", role: "constructor", label: "Job", required: false, width: 100 };
  expect(editor.run(changeSpot("s", changed))).toBe(true);
  expect(spots(editor)[0]?.node.attrs).toEqual({ kind: "title", ...changed });
  expect(editor.run(changeSpot("s", changed))).toBe(false);
  undo(editor.state, editor.dispatch);
  expect(writeTemplate(editor.state.doc)).toBe(before);
});

test("a setting of a spot can be taken away", () => {
  const editor = create(paragraph(spot("s", "client", "title")));
  editor.run(changeSpot("s", { width: 100, label: "Job" }));
  expect(editor.run(changeSpot("s", { width: null }))).toBe(true);
  expect(spots(editor)[0]?.node.attrs).toMatchObject({ width: null, label: "Job" });
});

test("a spot can't lose the label that it needs", () => {
  const editor = create(paragraph());
  editor.select(1);
  for (const kind of ["text", "checkbox"] as const) {
    editor.run(insertSpot({ kind, role: "client", label: "VAT ID" }));
    expect(editor.run(changeSpot(`${kind}_client`, { label: null }))).toBe(false);
    expect(editor.run(changeSpot(`${kind}_client`, { label: "" }))).toBe(false);
    expect(editor.run(changeSpot(`${kind}_client`, { label: "No." }))).toBe(true);
  }
});

test("a spot can't get the ID of another one, or one that isn't allowed", () => {
  const editor = create(paragraph(spot("s"), spot("t"), text("a")));
  for (const id of ["t", "", "A"]) expect(editor.run(changeSpot("s", { id }))).toBe(false);
  expect(editor.run(changeSpot("s", { role: "toString" }))).toBe(false);
  expect(editor.run(changeSpot("s", { id: "constructor" }))).toBe(true);
  // It is called something else now.
  expect(editor.run(changeSpot("s", { id: "z" }))).toBe(false);
});

const list = (...content: FileNode[]): FileNode => ({
  type: "bulletList",
  content: [{ type: "listItem", content }],
});
const together = (...content: FileNode[]): FileNode => ({ type: "keepTogether", content });

test.each([
  ["a paragraph", paragraph(text("x"))],
  ["a list", list(paragraph(text("x")))],
  ["such a block", together(paragraph(text("x")))],
])("a signature block comes after %s, in one step", (_name, block) => {
  const editor = create(block, paragraph(text("last")));
  editor.dispatch(editor.state.tr.setSelection(Selection.atStart(editor.state.doc)));
  const before = writeTemplate(editor.state.doc);
  const [first, last] = editor.state.doc.children;
  expect(editor.run(signatureBlock("client"))).toBe(true);
  const { doc } = editor.state;
  expect(doc.child(0)).toBe(first);
  expect(doc.child(2)).toBe(last);
  expect(doc.child(1).type.name).toBe("keepTogether");
  expect(editor.words).toBe(
    "x\nClient Ltd.\nSignature <sign_client>\nName <name_client>\nDate <date_client>\nlast",
  );
  // The cursor is at its end.
  editor.type(".");
  expect(editor.words).toContain("<date_client>.\n");
  undo(editor.state, editor.dispatch);
  undo(editor.state, editor.dispatch);
  expect(writeTemplate(editor.state.doc)).toBe(before);
});

test("a second signature block has other IDs, and one for no role can't be made", () => {
  const editor = create(paragraph(blank("x")));
  editor.run(signatureBlock("client"));
  editor.run(signatureBlock("client"));
  editor.run(signatureBlock("constructor"));
  const ids = spots(editor).map(({ node }) => node.attrs.id as unknown);
  expect(new Set(ids).size).toBe(9);
  expect(ids).toContain("sign_client_2");
  expect(ids).toContain("date_constructor");
  expect(editor.run(signatureBlock("toString"))).toBe(false);
});

test("a role whose name is still empty has a signature block too", () => {
  const editor = create(paragraph());
  editor.run(change("roles", "client", { id: "client", name: "" }));
  expect(editor.run(signatureBlock("client"))).toBe(true);
  expect(editor.words).toContain("\n\nSignature <sign_client>");
});
