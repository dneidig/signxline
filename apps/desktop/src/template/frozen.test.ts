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
