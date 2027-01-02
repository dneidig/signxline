import { redo, undo } from "prosemirror-history";
import { expect, test } from "vitest";
import { blank, Editor, paragraph, spot, text } from "../test/editor";
import type { Role, Variable } from "./format";
import { settingsOf } from "./schema";
import { add, change, entry, move, remove, set, uses } from "./settings";
import { writeTemplate } from "./write";

const variable = (id: string): Variable => ({ id, label: id.toUpperCase(), type: "text" });
const role = (id: string): Role => ({ id, name: id.toUpperCase() });
const variables = ["a", "b", "constructor"].map(variable);
const roles = ["a", "b", "constructor"].map(role);

// The blanks and the roles have the same IDs, which are two different things.
const create = () =>
  new Editor(
    [
      paragraph(text("1 "), blank("a"), text(" 2 "), blank("b"), blank("a")),
      paragraph(blank("a")),
      paragraph(spot("s1", "a"), text(" 3 "), spot("s2", "b"), spot("s3", "a")),
      paragraph(blank("constructor"), spot("s4", "constructor")),
    ],
    { variables, roles },
  );
const ids = ({ state }: Editor, list: "roles" | "variables") =>
  settingsOf(state.doc)[list].map(({ id }) => id);

// One undo brings back exactly what was there, and redo what came of it.
function isOneStep(editor: Editor, before: string): void {
  const after = writeTemplate(editor.state.doc);
  expect(after).not.toBe(before);
  expect(undo(editor.state, editor.dispatch)).toBe(true);
  expect(writeTemplate(editor.state.doc)).toBe(before);
  expect(undo(editor.state)).toBe(false);
  expect(redo(editor.state, editor.dispatch)).toBe(true);
  expect(writeTemplate(editor.state.doc)).toBe(after);
}

test.each([
  ["title", set("title", "New")],
  ["language", set("language", "de")],
  ["page", set("page", { size: "a4", font: "sans", margin: 40, fontSize: 9 })],
  ["notice", set("notice", "Ask somebody")],
  ["sources", set("sources", [{ title: "T", author: "A", url: "https://a.example", licence: "L" }])],
  ["footer", set("footer", { pageNumbers: false })],
])("%s is set in one step", (name, command) => {
  const editor = create();
  const before = writeTemplate(editor.state.doc);
  expect(editor.run(command)).toBe(true);
  const file = JSON.parse(writeTemplate(editor.state.doc)) as object;
  const old = JSON.parse(before) as object;
  const changed = Object.entries(file).filter(
    ([key, value]) =>
      JSON.stringify(value) !== JSON.stringify((old as Record<string, unknown>)[key]),
  );
  expect(changed.map(([key]) => key)).toEqual([name]);
  isOneStep(editor, before);
  // The same once more is no change.
  expect(editor.run(command)).toBe(false);
});

test("a setting can be taken away", () => {
  const editor = create();
  editor.run(set("notice", "N"));
  expect(editor.run(set("notice", null))).toBe(true);
  expect(writeTemplate(editor.state.doc)).not.toContain("notice");
});

test("the document keeps its own copy of what it is given", () => {
  const editor = create();
  const page: { size: "a4"; margin: number } = { size: "a4", margin: 40 };
  const added = { id: "new", label: "New", type: "text" as const };
  editor.run(set("page", page));
  editor.run(add("variables", added));
  page.margin = 50;
  added.label = "Changed";
  expect(settingsOf(editor.state.doc).page.margin).toBe(40);
  expect(entry(editor.state.doc, "variables", "new")?.label).toBe("New");
});

test("a blank and a role with the same ID are counted for themselves", () => {
  const { doc } = create().state;
  expect(["a", "b", "constructor", "toString"].map((id) => uses(doc, "variables", id))).toEqual([
    3, 1, 1, 0,
  ]);
  expect(["a", "b", "constructor", "toString"].map((id) => uses(doc, "roles", id))).toEqual([
    2, 1, 1, 0,
  ]);
});

test("adding puts an entry at the end", () => {
  const editor = create();
  const before = writeTemplate(editor.state.doc);
  expect(editor.run(add("variables", variable("new")))).toBe(true);
  expect(ids(editor, "variables")).toEqual(["a", "b", "constructor", "new"]);
  isOneStep(editor, before);
  expect(editor.run(add("roles", role("new")))).toBe(true);
  expect(ids(editor, "roles")).toEqual(["a", "b", "constructor", "new"]);
});

test("an ID that is taken or not allowed can't be added", () => {
  const editor = create();
  for (const id of ["a", "constructor", "", "A", "1", "a b"]) {
    expect(editor.run(add("variables", variable(id)))).toBe(false);
    expect(editor.run(add("roles", role(id)))).toBe(false);
  }
});

test("a renamed blank is renamed in the text in one step", () => {
  const editor = create();
  const before = writeTemplate(editor.state.doc);
  expect(editor.run(change("variables", "a", variable("z")))).toBe(true);
  expect(editor.words).toBe("1 [z] 2 [b][z]\n[z]\n<s1> 3 <s2><s3>\n[constructor]<s4>");
  expect(ids(editor, "variables")).toEqual(["z", "b", "constructor"]);
  // The role of the same ID isn't touched.
  expect(uses(editor.state.doc, "roles", "a")).toBe(2);
  isOneStep(editor, before);
});

test("a renamed role is renamed in its spots, which keep their IDs", () => {
  const editor = create();
  const before = writeTemplate(editor.state.doc);
  expect(editor.run(change("roles", "a", { id: "z", name: "Z" }))).toBe(true);
  expect(editor.words).toContain("<s1> 3 <s2><s3>");
  expect([uses(editor.state.doc, "roles", "z"), uses(editor.state.doc, "roles", "a")]).toEqual([
    2, 0,
  ]);
  expect(uses(editor.state.doc, "variables", "a")).toBe(3);
  isOneStep(editor, before);
});

test("constructor can be renamed, and something else can become it", () => {
  const editor = create();
  expect(editor.run(change("variables", "constructor", variable("c")))).toBe(true);
  expect(editor.run(change("variables", "a", variable("constructor")))).toBe(true);
  expect(ids(editor, "variables")).toEqual(["constructor", "b", "c"]);
  expect(uses(editor.state.doc, "variables", "constructor")).toBe(3);
});

test("a change that keeps the ID doesn't touch the text", () => {
  const editor = create();
  const { content } = editor.state.doc;
  const changed: Variable = { id: "b", label: "New", type: "choice", options: ["x"] };
  expect(editor.run(change("variables", "b", changed))).toBe(true);
  expect(entry(editor.state.doc, "variables", "b")).toEqual(changed);
  expect(editor.state.doc.content).toBe(content);
  expect(editor.run(change("variables", "b", changed))).toBe(false);
});

test("an ID can't become one that is taken or not allowed", () => {
  const editor = create();
  for (const id of ["b", "constructor", "", "A"]) {
    expect(editor.run(change("variables", "a", variable(id)))).toBe(false);
    expect(editor.run(change("roles", "a", role(id)))).toBe(false);
  }
  expect(editor.run(change("variables", "toString", variable("z")))).toBe(false);
});

test.each([
  ["a", 1, ["b", "a", "constructor"]],
  ["a", 2, ["b", "constructor", "a"]],
  ["constructor", 0, ["constructor", "a", "b"]],
])("%s moves to place %i", (id, to, order) => {
  const editor = create();
  const before = writeTemplate(editor.state.doc);
  expect(editor.run(move("variables", id, to))).toBe(true);
  expect(ids(editor, "variables")).toEqual(order);
  isOneStep(editor, before);
});

test("nothing moves out of its list or to where it is", () => {
  const editor = create();
  expect(editor.run(move("roles", "a", -1))).toBe(false);
  expect(editor.run(move("roles", "a", 0))).toBe(false);
  expect(editor.run(move("roles", "a", 3))).toBe(false);
  expect(editor.run(move("roles", "toString", 0))).toBe(false);
});

test("a deleted blank goes with its places, and undo brings back both", () => {
  const editor = create();
  const before = writeTemplate(editor.state.doc);
  expect(editor.run(remove("variables", "a"))).toBe(true);
  // The second paragraph is empty now, and stays.
  expect(editor.words).toBe("1  2 [b]\n\n<s1> 3 <s2><s3>\n[constructor]<s4>");
  expect(editor.state.doc.childCount).toBe(4);
  expect(ids(editor, "variables")).toEqual(["b", "constructor"]);
  isOneStep(editor, before);
});

test("a deleted blank from the middle of the list comes back there", () => {
  const editor = create();
  editor.run(remove("variables", "b"));
  undo(editor.state, editor.dispatch);
  expect(ids(editor, "variables")).toEqual(["a", "b", "constructor"]);
  expect(uses(editor.state.doc, "variables", "b")).toBe(1);
});

test("a deleted role goes with its spots, and undo brings back both", () => {
  const editor = create();
  const before = writeTemplate(editor.state.doc);
  expect(editor.run(remove("roles", "constructor"))).toBe(true);
  expect(editor.words).toContain("\n[constructor]");
  expect(editor.words).not.toContain("<s4>");
  expect(ids(editor, "roles")).toEqual(["a", "b"]);
  isOneStep(editor, before);
  expect(editor.run(remove("roles", "toString"))).toBe(false);
});

test("typing right before and after a change of the settings isn't joined with it", () => {
  const editor = create();
  editor.select(1);
  editor.type("x");
  editor.run(remove("variables", "a"));
  editor.type("y");
  undo(editor.state, editor.dispatch);
  expect(editor.words).toMatch(/^x1 {2}2/);
  undo(editor.state, editor.dispatch);
  expect(editor.words).toMatch(/^x1 \[a\] 2/);
  undo(editor.state, editor.dispatch);
  expect(editor.words).toMatch(/^1 \[a\] 2/);
  expect(undo(editor.state)).toBe(false);
});
