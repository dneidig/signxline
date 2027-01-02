import { describe, expect, test } from "vitest";
import { isSame } from "./same";

type Json = Record<string, unknown>;

const text = (value: string, ...marks: string[]): Json => ({
  type: "text",
  text: value,
  ...(marks.length > 0 && { marks: marks.map((type) => ({ type })) }),
});
const paragraph = (...content: Json[]): Json => ({ type: "paragraph", content });
const cell = (attrs?: Json): Json => ({ type: "tableCell", attrs, content: [paragraph()] });
const table = (...rows: Json[][]): Json => ({
  type: "table",
  content: rows.map((content) => ({ type: "tableRow", content })),
});
const spot = (more: Json = {}): Json =>
  paragraph({ type: "spot", attrs: { id: "s", role: "r", kind: "text", label: "L", ...more } });

function file(content: Json[], more: Json = {}): Json {
  const settings = { title: "T", language: "en", page: { size: "a4" }, roles: [], variables: [] };
  return { format: "f", version: 1, ...settings, ...more, body: { type: "doc", content } };
}

// As they come from a file, so without what is undefined.
const parsed = (value: unknown): unknown => JSON.parse(JSON.stringify(value));

function compare(a: unknown, b: unknown, options = {}): boolean {
  const [first, second] = [parsed(a), parsed(b)];
  const result = isSame(first, second, options);
  expect(isSame(second, first, options)).toBe(result);
  // It may not change what it was given.
  expect([first, second]).toEqual([parsed(a), parsed(b)]);
  return result;
}

const some = paragraph(text("a"));

describe("means the same", () => {
  test.each<[string, Json, Json]>([
    ["nothing differs", file([some]), file([some])],
    [
      "another order of the names",
      file([{ type: "heading", attrs: { level: 1 }, content: [] }]),
      file([{ content: [], attrs: { level: 1 }, type: "heading" }]),
    ],
    ["null for an alignment", file([{ ...some, attrs: { textAlign: null } }]), file([some])],
    ["null for a label", file([spot({ required: null, width: null })]), file([spot()])],
    [
      "null for a list's start and kind",
      file([{ type: "orderedList", attrs: { start: null, type: null }, content: [] }]),
      file([{ type: "orderedList", content: [] }]),
    ],
    [
      "null in a cell",
      file([table([cell({ colwidth: null, colspan: null, rowspan: null })])]),
      file([table([cell()])]),
    ],
    [
      "a cell that spans one",
      file([table([cell({ colspan: 1, rowspan: 1, colwidth: [2] })])]),
      file([table([cell({ colwidth: [2] })])]),
    ],
    ["empty marks", file([paragraph({ ...text("a"), marks: [] })]), file([some])],
    ["empty attributes", file([{ ...some, attrs: {} }]), file([some])],
    ["an empty paragraph", file([{ type: "paragraph", content: [] }]), file([{ type: "paragraph" }])],
    ["an empty footer", file([some], { footer: {} }), file([some])],
    [
      "a text in pieces",
      file([paragraph(text("a", "bold"), text("b", "bold"), text("c", "bold"))]),
      file([paragraph(text("abc", "bold"))]),
    ],
    [
      "pieces with and without empty marks",
      file([paragraph({ ...text("a"), marks: [] }, text("b"))]),
      file([paragraph(text("ab"))]),
    ],
    [
      "marks in another order",
      file([paragraph(text("a", "underline", "bold", "italic"))]),
      file([paragraph(text("a", "italic", "underline", "bold"))]),
    ],
    [
      "pieces with marks in another order",
      file([paragraph(text("a", "italic", "bold"), text("b", "bold", "italic"))]),
      file([paragraph(text("ab", "bold", "italic"))]),
    ],
  ])("%s", (_, a, b) => {
    expect(compare(a, b)).toBe(true);
  });
});

describe("differs", () => {
  const named = (name: string) =>
    JSON.parse(`{ "type": "paragraph", "attrs": { "${name}": "x" } }`) as Json;
  test.each<[string, unknown, unknown]>([
    ["another text", file([some]), file([paragraph(text("b"))])],
    ["a missing node", file([some, some]), file([some])],
    ["another node", file([{ type: "pageBreak" }]), file([{ type: "horizontalRule" }])],
    ["nodes in another order", file([some, spot()]), file([spot(), some])],
    ["a missing mark", file([paragraph(text("a", "bold"))]), file([some])],
    ["another mark", file([paragraph(text("a", "bold"))]), file([paragraph(text("a", "italic"))])],
    ["a mark twice", file([paragraph(text("a", "bold", "bold"))]), file([paragraph(text("a", "bold"))])],
    [
      "a mark on a part",
      file([paragraph(text("a", "bold"), text("b"))]),
      file([paragraph(text("ab", "bold"))]),
    ],
    [
      "something more in a mark",
      file([paragraph({ type: "text", text: "a", marks: [{ type: "bold", x: 1 }] })]),
      file([paragraph(text("a", "bold"))]),
    ],
    ["a missing attribute", file([{ ...some, attrs: { textAlign: "left" } }]), file([some])],
    ["another attribute", file([spot({ width: 24 })]), file([spot({ width: 25 })])],
    ["a false and none", file([spot({ required: false })]), file([spot()])],
    ["a number and its text", file([spot({ label: "1" })]), file([spot({ label: 1 })])],
    ["an unknown attribute", file([{ ...some, attrs: { x: 1 } }]), file([some])],
    ["null for an unknown attribute", file([{ ...some, attrs: { x: null } }]), file([some])],
    ["null for an attribute of another node", file([{ ...some, attrs: { width: null } }]), file([some])],
    ["empty attributes where there are none", file([{ type: "pageBreak", attrs: {} }]), file([{ type: "pageBreak" }])],
    ["empty marks where there are none", file([{ ...some, marks: [] }]), file([some])],
    ["null for one that is needed", file([spot({ role: null })]), file([spot({ role: undefined })])],
    ["null for the attributes", file([{ ...some, attrs: null }]), file([some])],
    ["an unknown name in a node", file([{ ...some, x: 1 }]), file([some])],
    ["a name like a prototype's", file([named("__proto__")]), file([{ type: "paragraph" }])],
    ["a name like a method's", file([named("constructor")]), file([{ type: "paragraph" }])],
    ["a merged cell", file([table([cell({ colspan: 2 })])]), file([table([cell()])])],
    ["a span outside a table", file([{ ...some, attrs: { colspan: 1 } }]), file([some])],
    ["a cell of another kind", file([table([cell()])]), file([table([{ ...cell(), type: "tableHeader" }])])],
    ["a width", file([table([cell({ colwidth: [1] })])]), file([table([cell()])])],
    [
      "an empty list",
      file([{ type: "bulletList", content: [] }]),
      file([{ type: "bulletList" }]),
    ],
    ["texts around a node", file([paragraph(text("a"), { type: "hardBreak" }, text("b"))]), file([paragraph(text("ab"))])],
    ["a setting", file([some], { title: "U" }), file([some])],
    ["a missing setting", file([some], { notice: "" }), file([some])],
    ["an empty list of sources", file([some], { sources: [] }), file([some])],
    ["null for a setting", file([some], { notice: null }), file([some])],
    ["null in the page", file([some], { page: { size: "a4", margin: null } }), file([some])],
    ["a footer", file([some], { footer: { pageNumbers: true } }), file([some])],
    ["an unknown setting", file([some], { x: 1 }), file([some])],
    [
      "roles in another order",
      file([some], { roles: [{ id: "a" }, { id: "b" }] }),
      file([some], { roles: [{ id: "b" }, { id: "a" }] }),
    ],
    ["another format", file([some]), { ...file([some]), format: "g" }],
    ["another version", file([some]), { ...file([some]), version: 2 }],
    ["no body", file([some]), { ...file([some]), body: undefined }],
    ["an array for an object", { ...file([some]), page: [] }, { ...file([some]), page: {} }],
    ["no object", file([some]), null],
    ["a list", file([some]), []],
  ])("%s", (_, a, b) => {
    expect(compare(a, b)).toBe(false);
  });
});

describe("a width in one cell of a column", () => {
  const one = file([table([cell(), cell({ colwidth: [2] })], [cell({ colwidth: [1] }), cell()])]);
  const all = file([
    table(
      [cell({ colwidth: [1] }), cell({ colwidth: [2] })],
      [cell({ colwidth: [1] }), cell({ colwidth: [2] })],
    ),
  ]);

  test("counts as one in all, if asked", () => {
    expect(compare(one, all, { columnWidths: true })).toBe(true);
    expect(compare(one, all)).toBe(false);
  });

  test("isn't made up, moved or changed", () => {
    const options = { columnWidths: true };
    const none = file([table([cell(), cell()], [cell(), cell()])]);
    expect(compare(one, none, options)).toBe(false);
    const moved = file([table([cell({ colwidth: [2] }), cell({ colwidth: [1] })], [cell(), cell()])]);
    expect(compare(one, moved, options)).toBe(false);
    const odd = file([
      table([cell({ colwidth: [3] }), cell({ colwidth: [2] })], [cell({ colwidth: [1] }), cell()]),
    ]);
    expect(compare(odd, all, options)).toBe(false);
  });
});
