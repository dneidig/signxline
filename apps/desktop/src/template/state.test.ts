// What the editor does by itself after a change, and how far back one can undo.
import { closeHistory, redo, undo } from "prosemirror-history";
import { Slice } from "prosemirror-model";
import { AllSelection } from "prosemirror-state";
import { expect, test } from "vitest";
import { Editor, paragraph, spot, text } from "../test/editor";
import { oneStep } from "./history";
import { schema, settingsOf } from "./schema";
import { set } from "./settings";
import { changeSpot } from "./spots";
import { STEPS } from "./state";
import { writeTemplate } from "./write";

const roles = [{ id: "client", name: "Client" }];
const create = (...content: Parameters<typeof paragraph>) =>
  new Editor([paragraph(...content), paragraph(text("end"))], { roles });

// Copies what is at `from` to `to`, as the clipboard does.
function copy(editor: Editor, from: number, size: number, to: number): void {
  const { doc, tr } = editor.state;
  editor.dispatch(tr.replaceRange(to, to, doc.slice(from, from + size)));
}

test("a spot copied behind its original gets a new ID", () => {
  const editor = create(text("a "), spot("s"), text(" b"));
  copy(editor, 3, 1, 6);
  expect(editor.words).toBe("a <s> b<s_2>\nend");
});

test("a spot copied before its original gets a new ID", () => {
  const editor = create(text("a "), spot("s"), text(" b"));
  copy(editor, 3, 1, 1);
  expect(editor.words).toBe("<s_2>a <s> b\nend");
  // Right before and right behind it.
  copy(editor, 4, 1, 4);
  expect(editor.words).toBe("<s_2>a <s_3><s> b\nend");
  copy(editor, 5, 1, 6);
  expect(editor.words).toBe("<s_2>a <s_3><s><s_4> b\nend");
});

test("a copy and its new ID are one step", () => {
  const editor = create(text("a "), spot("s"));
  const before = writeTemplate(editor.state.doc);
  copy(editor, 3, 1, 1);
  const after = writeTemplate(editor.state.doc);
  undo(editor.state, editor.dispatch);
  expect(writeTemplate(editor.state.doc)).toBe(before);
  redo(editor.state, editor.dispatch);
  expect(writeTemplate(editor.state.doc)).toBe(after);
});

test("new IDs belong to a step of its own too", () => {
  const editor = create(spot("s"));
  const copied = editor.state.doc.slice(1, 2);
  editor.select(1);
  editor.type("x");
  editor.dispatch(oneStep(editor.state.tr.replaceSelection(copied)));
  editor.type("y");
  const seen = [editor.words];
  while (undo(editor.state, editor.dispatch)) seen.push(editor.words);
  expect(seen).toEqual(["x<s_2>y<s>\nend", "x<s_2><s>\nend", "x<s>\nend", "<s>\nend"]);
});

test("a copied paragraph with several spots", () => {
  const editor = create(spot("a"), spot("a_2"), spot("constructor"));
  const { doc, tr } = editor.state;
  const first = doc.child(0);
  editor.dispatch(tr.insert(0, [first, first]));
  expect(editor.words).toBe(
    "<a_3><a_5><constructor_2>\n<a_4><a_6><constructor_3>\n<a><a_2><constructor>\nend",
  );
});

test("cut and paste keeps the ID", () => {
  const editor = create(text("a "), spot("s"), text(" b"));
  const cut = editor.state.doc.slice(3, 4);
  editor.dispatch(editor.state.tr.delete(3, 4));
  const paste = () => editor.dispatch(editor.state.tr.replaceRange(1, 1, cut));
  paste();
  expect(editor.words).toBe("<s>a  b\nend");
  // Pasted once more, it is a copy.
  paste();
  expect(editor.words).toBe("<s_2><s>a  b\nend");
});

test("a spot that is moved in one change keeps its ID", () => {
  const editor = create(text("a "), spot("s"), text(" b"));
  const { doc, tr } = editor.state;
  const node = doc.nodeAt(3);
  if (node === null) throw new Error("no spot");
  editor.dispatch(tr.delete(3, 4).insert(1, node));
  expect(editor.words).toBe("<s>a  b\nend");
});

test("a copy in the place of the original keeps the ID, and so does the first of two", () => {
  const editor = create(text("a "), spot("s"));
  const copied = editor.state.doc.slice(3, 4);
  editor.dispatch(editor.state.tr.replace(3, 4, copied));
  expect(editor.words).toBe("a <s>\nend");
  const twice = new Slice(copied.content.append(copied.content), 0, 0);
  editor.dispatch(editor.state.tr.replace(3, 4, twice));
  expect(editor.words).toBe("a <s><s_2>\nend");
});

test("without the original, the first copy keeps the ID", () => {
  const editor = create(text("a "), spot("s"), text(" b"));
  const { doc, tr } = editor.state;
  const node = doc.nodeAt(3);
  if (node === null) throw new Error("no spot");
  // The second copy stands where the original was.
  editor.dispatch(tr.insert(4, node).delete(3, 4).insert(1, node));
  expect(editor.words).toBe("<s>a <s_2> b\nend");
});

test("a spot that gets the ID of another one in some other way gives it back", () => {
  const editor = create(spot("s"), spot("t"));
  editor.dispatch(editor.state.tr.setNodeAttribute(1, "id", "t"));
  expect(editor.words).toBe("<t_2><t>\nend");
});

test("a spot keeps its ID when its paragraph becomes something else", () => {
  const editor = create(text("a"), spot("s"));
  const { heading } = schema.nodes;
  editor.dispatch(editor.state.tr.setBlockType(1, 1, heading, { level: 1 }));
  editor.dispatch(editor.state.tr.split(2));
  expect(editor.words).toBe("a\n<s>\nend");
});

test("nothing is changed where no ID is repeated", () => {
  const editor = create(spot("s"));
  editor.done = [];
  editor.dispatch(editor.state.tr.insertText("x", 1));
  expect(editor.done).toHaveLength(1);
});

test("everything deleted leaves one empty paragraph", () => {
  const editor = create(spot("s"));
  const { doc, tr } = editor.state;
  editor.dispatch(tr.setSelection(new AllSelection(doc)).deleteSelection());
  expect(editor.state.doc.children.map(({ type, childCount }) => [type.name, childCount])).toEqual([
    ["paragraph", 0],
  ]);
});

test("a changed spot and the typing around it are steps of their own", () => {
  const editor = create(spot("s"));
  editor.select(2);
  editor.type("x");
  editor.run(changeSpot("s", { id: "t" }));
  editor.type("y");
  const seen = [editor.words];
  while (undo(editor.state, editor.dispatch)) seen.push(editor.words);
  expect(seen).toEqual(["<t>xy\nend", "<t>x\nend", "<s>x\nend", "<s>\nend"]);
});

test("the 500th step can be undone", () => {
  const editor = create();
  editor.select(1);
  // Settings and text in turn, more of them than the history has to keep.
  for (let step = 1; step <= STEPS + 100; step++) {
    if (step % 2 === 0) editor.run(set("title", `Title ${step}`));
    else editor.dispatch(closeHistory(editor.state.tr.insertText("x")));
  }
  for (let step = STEPS + 100; step > 100; step--) {
    expect(undo(editor.state, editor.dispatch)).toBe(true);
  }
  expect(settingsOf(editor.state.doc).title).toBe("Title 100");
  expect(editor.words).toBe(`${"x".repeat(50)}\nend`);
});
