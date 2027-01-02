// The app freezes `Object.prototype` (`freezePrototype` in tauri.conf.json). This has a file
// of its own, because nothing in the same process could thaw it again.
import { expect, test } from "vitest";
import { readText, SAMPLES } from "../test/template";

test("the editor works with Object.prototype frozen", async () => {
  Object.freeze(Object.prototype);
  // Loaded only now.
  const { EditorState } = await import("prosemirror-state");
  const { history, undo, redo } = await import("prosemirror-history");
  const { tableEditing } = await import("prosemirror-tables");
  const { readTemplate } = await import("./read");
  const { schema } = await import("./schema");
  const { writeTemplate } = await import("./write");

  const doc = readTemplate(readText(SAMPLES, "every-node.json"));
  let state = EditorState.create({ doc, plugins: [history(), tableEditing()] });
  const apply = (tr: typeof state.tr) => (state = state.apply(tr));
  const before = writeTemplate(state.doc);
  apply(
    state.tr
      .insertText("constructor ", 1)
      .addMark(0, state.doc.content.size, schema.marks.bold.create())
      .setDocAttribute("title", "__proto__"),
  );
  const after = writeTemplate(state.doc);
  expect(after).toContain('"title":"__proto__"');
  expect(after).toContain("constructor ");
  expect(undo(state, apply)).toBe(true);
  expect(writeTemplate(state.doc)).toBe(before);
  expect(redo(state, apply)).toBe(true);
  expect(writeTemplate(state.doc)).toBe(after);
  expect(Object.isFrozen(Object.prototype)).toBe(true);
});

test("its own changes work with it too", async () => {
  Object.freeze(Object.prototype);
  const { undo } = await import("prosemirror-history");
  const { Editor, paragraph } = await import("../test/editor");
  const { remove } = await import("./settings");
  const { insertSpot, signatureBlock } = await import("./spots");

  const roles = [{ id: "constructor", name: "constructor" }];
  const editor = new Editor([paragraph()], { roles });
  editor.select(1);
  editor.type("{{constructor}}{{sign: constructor}}");
  expect(editor.run(insertSpot({ kind: "sign", role: "constructor" }))).toBe(true);
  const copied = editor.state.doc.slice(2, 3);
  editor.dispatch(editor.state.tr.replaceRange(1, 1, copied));
  expect(editor.run(signatureBlock("constructor"))).toBe(true);
  const before = editor.words;
  expect(before).toContain(
    "<sign_constructor_3>[constructor]<sign_constructor><sign_constructor_2>",
  );
  expect(editor.run(remove("variables", "constructor"))).toBe(true);
  expect(editor.words).not.toContain("[constructor]");
  expect(undo(editor.state, editor.dispatch)).toBe(true);
  expect(editor.words).toBe(before);
  expect(Object.isFrozen(Object.prototype)).toBe(true);
});
