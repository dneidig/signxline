import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { DOMSerializer, type Node } from "prosemirror-model";
import { EditorState, TextSelection } from "prosemirror-state";
import { addRowAfter, TableMap, tableNodeTypes } from "prosemirror-tables";
import { describe, expect, test } from "vitest";
import { agreements, find, formatSchema, jsonNames, readText, SAMPLES, WRITTEN } from "../test/template";
import { SPOT_KINDS, type FileNode } from "./format";
import { CannotRead, readTemplate } from "./read";
import { isSame } from "./same";
import { schema, settingsOf } from "./schema";
import { writeTemplate } from "./write";

interface File {
  [name: string]: unknown;
  body: FileNode;
}

const sample = (name: string) => readText(SAMPLES, `${name}.json`);
const parse = (text: string) => JSON.parse(text) as File;
const written = (doc: Node) => parse(writeTemplate(doc));

// The empty template with something else in it.
function withBody(...content: unknown[]): string {
  return JSON.stringify({ ...parse(sample("empty")), body: { type: "doc", content } });
}

describe("the schema has what the format has", () => {
  interface Definition {
    properties: { type?: { const?: string }; attrs?: { properties: Record<string, unknown> } };
  }
  const { $defs: definitions } = formatSchema() as { $defs: Record<string, Definition> };
  const nodes = Object.values(definitions).filter(
    ({ properties }) => properties.type?.const !== undefined && !("label" in properties),
  );

  test("its nodes and their attributes", () => {
    const ofFormat = nodes.map(({ properties: { type, attrs } }) => [
      type?.const,
      Object.keys(attrs?.properties ?? {}).sort(),
    ]);
    const ofSchema = Object.values(schema.nodes).map((type) => [
      type.name,
      // The root's are the settings of the file.
      type === schema.topNodeType ? [] : Object.keys(type.spec.attrs ?? {}).sort(),
    ]);
    expect(ofSchema.sort()).toEqual(ofFormat.sort());
  });

  test("its marks and its settings", () => {
    const { mark } = definitions;
    expect(Object.keys(schema.marks)).toEqual((mark?.properties.type as { enum: string[] }).enum);
    const { properties } = formatSchema() as { properties: Record<string, unknown> };
    const settings = Object.keys(properties).filter(
      (name) => !["format", "version", "body"].includes(name),
    );
    expect(Object.keys(schema.topNodeType.spec.attrs ?? {}).sort()).toEqual(settings.sort());
  });

  test("the first sample has every one of them", () => {
    const doc = readTemplate(sample("every-node"));
    const [nodes, marks, set] = [new Set([doc.type.name]), new Set<string>(), new Set<string>()];
    const add = (node: Node) => {
      nodes.add(node.type.name);
      node.marks.forEach((mark) => marks.add(mark.type.name));
      for (const [name, value] of Object.entries(node.attrs)) {
        if (value !== null) set.add(`${node.type.name}.${name}`);
      }
    };
    add(doc);
    doc.descendants(add);
    expect([...nodes].sort()).toEqual(Object.keys(schema.nodes).sort());
    expect([...marks].sort()).toEqual(Object.keys(schema.marks).sort());
    const all = Object.values(schema.nodes).flatMap((type) =>
      Object.keys(type.spec.attrs ?? {}).map((name) => `${type.name}.${name}`),
    );
    expect([...set].sort()).toEqual(all.sort());
    expect(find(doc, "spot").map(({ node }) => String(node.attrs.kind))).toEqual(
      expect.arrayContaining([...SPOT_KINDS]),
    );
  });
});

describe("goes through the editor and comes back with the same meaning", () => {
  test("there are agreements to read", () => {
    expect(agreements().length).toBe(9);
  });

  test.each(agreements())("%s", (_, text) => {
    const doc = readTemplate(text);
    expect(isSame(written(doc), parse(text))).toBe(true);
    // Once written by the editor, nothing changes any more.
    expect(writeTemplate(readTemplate(writeTemplate(doc)))).toBe(writeTemplate(doc));
  });

  const names = jsonNames(SAMPLES);

  test("the folders have the same files", () => {
    expect(names).toEqual([
      "constructor.json",
      "empties.json",
      "empty.json",
      "every-node.json",
      "nulls.json",
    ]);
    expect(jsonNames(WRITTEN)).toEqual(names);
  });

  // After a change that is meant: UPDATE_SAMPLES=1 npm test
  test.each(names)("the sample %s", (name) => {
    const text = readText(SAMPLES, name);
    const result = `${writeTemplate(readTemplate(text))}\n`;
    expect(isSame(parse(result), parse(text))).toBe(true);
    if (process.env.UPDATE_SAMPLES === "1") writeFileSync(join(WRITTEN, name), result);
    expect(result).toBe(readText(WRITTEN, name));
  });
});

test("empty marks, attributes, content and footer open, and aren't written", () => {
  const text = sample("empties");
  for (const empty of ['"marks": []', '"attrs": {}', '"content": []', '"footer": {}']) {
    expect(text).toContain(empty);
  }
  expect(writeTemplate(readTemplate(text))).not.toMatch(/"(marks|attrs|content|footer)":(\[\]|\{\})/);
});

test("what isn't set isn't written, also after an edit in the table", () => {
  const text = sample("nulls");
  const doc = readTemplate(text);
  const unset = [...text.matchAll(/"(\w+)": null/g)].map(([, name]) => name);
  const optional = ["textAlign", "start", "type", "label", "required", "width"];
  expect(new Set(unset)).toEqual(new Set([...optional, "colwidth", "colspan", "rowspan"]));
  const [first] = find(doc, "tableCell");
  const selection = TextSelection.create(doc, (first?.at ?? 0) + 2);
  let state = EditorState.create({ doc, selection });
  state = state.apply(state.tr.insertText("more "));
  expect(addRowAfter(state, (tr) => (state = state.apply(tr)))).toBe(true);

  expect(writeTemplate(state.doc)).not.toMatch(/null|colspan|rowspan|colwidth/);
  const { body } = written(state.doc);
  const table = body.content?.[3];
  expect(table?.content?.length).toBe(3);
  expect(JSON.stringify(table)).toContain('"more C"');
  for (const row of table?.content ?? []) {
    for (const cell of row.content ?? []) expect(Object.keys(cell)).toEqual(["type", "content"]);
  }
  const spots = body.content?.[1]?.content ?? [];
  expect(spots.map(({ attrs }) => attrs?.kind)).toEqual([...SPOT_KINDS]);
  for (const { attrs } of spots) {
    const hasLabel = attrs?.kind === "text" || attrs?.kind === "checkbox";
    expect(Object.keys(attrs ?? {})).toEqual(["id", "role", "kind", ...(hasLabel ? ["label"] : [])]);
  }
});

test("a blank, a role and a spot called constructor", () => {
  const doc = readTemplate(sample("constructor"));
  expect(settingsOf(doc).roles).toEqual([{ id: "constructor", name: "constructor" }]);
  expect(settingsOf(doc).variables[0]?.id).toBe("constructor");
  expect(find(doc, "variable")[0]?.node.attrs.id).toBe("constructor");
  expect(find(doc, "spot")[0]?.node.attrs).toMatchObject({ id: "constructor", role: "constructor" });
});

test("marks on a spot or a line break aren't written", () => {
  const doc = readTemplate(sample("every-node"));
  let state = EditorState.create({ doc });
  const { bold, italic, underline } = schema.marks;
  for (const mark of [underline, bold, italic]) {
    state = state.apply(state.tr.addMark(0, state.doc.content.size, mark.create()));
  }
  for (const type of ["spot", "hardBreak", "variable"]) {
    for (const { node } of find(state.doc, type)) expect(node.marks.length).toBe(3);
  }
  const all = [{ type: "bold" }, { type: "italic" }, { type: "underline" }];
  const seen = new Set<string>();
  const look = ({ type, marks, content }: FileNode) => {
    seen.add(type);
    expect(marks).toEqual(type === "text" || type === "variable" ? all : undefined);
    content?.forEach(look);
  };
  look(written(state.doc).body);
  expect(seen.size).toBe(Object.keys(schema.nodes).length);
  // So it can be read again.
  readTemplate(writeTemplate(state.doc));
});

test("an empty heading is written as an empty paragraph with its alignment", () => {
  const { heading, paragraph } = schema.nodes;
  const attrs = settingsOf(readTemplate(sample("empty")));
  const doc = schema.topNodeType.create({ ...attrs }, [
    heading.create({ level: 2, textAlign: "center" }),
    heading.create({ level: 1 }),
    heading.create({ level: 3, textAlign: "right" }, schema.text("a")),
    paragraph.create(),
  ]);
  doc.check();
  expect(written(doc).body.content).toEqual([
    { type: "paragraph", attrs: { textAlign: "center" } },
    { type: "paragraph" },
    { type: "heading", attrs: { level: 3, textAlign: "right" }, content: [{ type: "text", text: "a" }] },
    { type: "paragraph" },
  ]);
  readTemplate(writeTemplate(doc));
});

test("the names have the order of the example, whatever order they came in", () => {
  const text = readText(WRITTEN, "every-node.json");
  // JSON.parse keeps the order, so this turns around every object.
  const backwards = JSON.parse(text, (_, value: unknown) =>
    typeof value === "object" && value !== null && !Array.isArray(value)
      ? Object.fromEntries(Object.entries(value).reverse())
      : value,
  ) as File;
  expect(Object.keys(backwards)[0]).toBe("body");
  expect(`${writeTemplate(readTemplate(JSON.stringify(backwards)))}\n`).toBe(text);
});

describe("isn't opened", () => {
  const a = { type: "text", text: "secret" };
  const spot = { id: "s", role: "r", kind: "sign" };
  const inParagraph = (...content: unknown[]) => withBody({ type: "paragraph", content });
  const inTable = (attrs: unknown) => {
    const cell = { type: "tableCell", attrs, content: [{ type: "paragraph" }] };
    return withBody({ type: "table", content: [{ type: "tableRow", content: [cell] }] });
  };
  const withSetting = (setting: object) =>
    JSON.stringify({ ...parse(sample("empty")), ...setting });
  test.each<[string, string]>([
    ["no JSON", "secret"],
    ["no object", "null"],
    ["a list", "[]"],
    ["an empty object", "{}"],
    ["an unknown node", withBody({ type: "secret" })],
    ["an unknown node with content", withBody({ type: "quote", content: [{ type: "paragraph", content: [a] }] })],
    ["a node with a method's name", withBody({ type: "constructor" })],
    ["an unknown mark", inParagraph({ ...a, marks: [{ type: "strike" }] })],
    ["a mark with something more", inParagraph({ ...a, marks: [{ type: "bold", attrs: { x: 1 } }] })],
    ["a mark twice", inParagraph({ ...a, marks: [{ type: "bold" }, { type: "bold" }] })],
    ["a mark on a line break", inParagraph({ type: "hardBreak", marks: [{ type: "bold" }] })],
    ["a mark on a spot", inParagraph({ type: "spot", attrs: spot, marks: [{ type: "bold" }] })],
    ["a mark on a paragraph", withBody({ type: "paragraph", marks: [{ type: "bold" }] })],
    ["an unknown attribute", withBody({ type: "paragraph", attrs: { indent: 1 } })],
    ["null for an unknown attribute", withBody({ type: "paragraph", attrs: { indent: null } })],
    ["null for an attribute of another node", withBody({ type: "paragraph", attrs: { width: null } })],
    ["empty attributes where there are none", withBody({ type: "pageBreak", attrs: {} })],
    ["an unknown name in a node", withBody({ type: "paragraph", secret: 1 })],
    ["attributes where there are none", withBody({ type: "pageBreak", attrs: { x: 1 } })],
    ["content where there is none", withBody({ type: "pageBreak", content: [{ type: "paragraph" }] })],
    ["text in a node", withBody({ type: "paragraph", text: "secret" })],
    ["an alignment that there isn't", withBody({ type: "paragraph", attrs: { textAlign: "justify" } })],
    ["a level that there isn't", withBody({ type: "heading", attrs: { level: 4 }, content: [a] })],
    ["a heading without its level", withBody({ type: "heading", content: [a] })],
    ["an empty heading", withBody({ type: "heading", attrs: { level: 1 } })],
    ["a numbering that there isn't", withBody({ type: "orderedList", attrs: { type: "x" }, content: [{ type: "listItem", content: [{ type: "paragraph" }] }] })],
    ["a spot without a role", inParagraph({ type: "spot", attrs: { ...spot, role: undefined } })],
    ["a spot of another kind", inParagraph({ type: "spot", attrs: { ...spot, kind: "stamp" } })],
    ["a blank without an ID", inParagraph({ type: "variable" })],
    ["an empty text", inParagraph({ type: "text", text: "" })],
    ["text outside a paragraph", withBody(a)],
    ["nothing in the body", withBody()],
    ["a page break in a frame", withBody({ type: "keepTogether", content: [{ type: "pageBreak" }] })],
    ["a list that begins with a list", withBody({ type: "bulletList", content: [{ type: "listItem", content: [{ type: "bulletList", content: [{ type: "listItem", content: [{ type: "paragraph" }] }] }] }] })],
    ["a heading in a cell", withBody({ type: "table", content: [{ type: "tableRow", content: [{ type: "tableCell", content: [{ type: "heading", attrs: { level: 1 }, content: [a] }] }] }] })],
    ["a merged cell", inTable({ colspan: 2 })],
    ["a cell over two rows", inTable({ rowspan: 2 })],
    ["a cell with two widths", inTable({ colwidth: [1, 2] })],
    ["a body of another type", withSetting({ body: { type: "paragraph" } })],
    ["a body with attributes", withSetting({ body: { type: "doc", attrs: { title: "secret" }, content: [{ type: "paragraph" }] } })],
    ["an unknown setting", withSetting({ secret: 1 })],
    ["an unknown setting of the page", withSetting({ page: { size: "a4", colour: "secret" } })],
    ["a page without its size", withSetting({ page: {} })],
    ["a size that there isn't", withSetting({ page: { size: "a3" } })],
    ["a font that there isn't", withSetting({ page: { size: "a4", font: "mono" } })],
    ["a margin that is a text", withSetting({ page: { size: "a4", margin: "wide" } })],
    ["a font size that is a text", withSetting({ page: { size: "a4", fontSize: "11" } })],
    ["a footer with a text", withSetting({ footer: { pageNumbers: "no" } })],
    ["a default that is a number", withSetting({ variables: [{ id: "a", label: "A", type: "text", default: 5 }] })],
    ["null for a blank's help", withSetting({ variables: [{ id: "a", label: "A", type: "text", help: null }] })],
    ["a blank that is required by a text", withSetting({ variables: [{ id: "a", label: "A", type: "text", required: "yes" }] })],
    ["a format that is a number", withSetting({ variables: [{ id: "a", label: "A", type: "date", format: 1 }] })],
    ["changes of a source that are a number", withSetting({ sources: [{ title: "a", author: "b", url: "c", licence: "d", changes: 1 }] })],
    ["an unknown field of a role", withSetting({ roles: [{ id: "a", name: "A", secret: 1 }] })],
    ["a role without a name", withSetting({ roles: [{ id: "a" }] })],
    ["an unknown type of a blank", withSetting({ variables: [{ id: "a", label: "A", type: "colour" }] })],
    ["a choice without options", withSetting({ variables: [{ id: "a", label: "A", type: "choice" }] })],
    ["no title", withSetting({ title: undefined })],
    ["null for a setting", withSetting({ notice: null })],
    ["another format", withSetting({ format: "secret" })],
    ["a newer version", withSetting({ version: 2 })],
  ])("%s", (_, text) => {
    let thrown: unknown;
    try {
      readTemplate(text);
    } catch (error) {
      thrown = error;
    }
    expect(thrown).toBeInstanceOf(CannotRead);
    const { message, name, cause } = thrown as CannotRead;
    expect([name, message, cause]).toEqual(["CannotRead", "the editor can't hold this template", undefined]);
  });

  test("the file that these are made from is opened", () => {
    readTemplate(withBody({ type: "paragraph", content: [a] }));
    readTemplate(inParagraph({ type: "spot", attrs: spot }));
    readTemplate(inTable({ colwidth: [1] }));
    readTemplate(withSetting({ roles: [{ id: "a", name: "A" }] }));
    readTemplate(withSetting({ variables: [{ id: "a", label: "A", type: "text", default: "5" }] }));
    const source = { title: "a", author: "b", url: "c", licence: "d", changes: "e" };
    readTemplate(withSetting({ sources: [source], footer: { pageNumbers: false } }));
  });
});

test("what only the format's own rules forbid is read, so that a page loaded again can show it", () => {
  const text = JSON.stringify({
    ...parse(withBody({ type: "paragraph", content: [{ type: "variable", attrs: { id: "gone" } }] })),
    title: "",
    language: "",
    page: { size: "letter", margin: 1000 },
  });
  expect(writeTemplate(readTemplate(text))).toBe(text);
});

test("a document without its settings can't be made", () => {
  const content = schema.nodes.paragraph.create();
  expect(() => schema.topNodeType.create(null, content)).toThrow("that the format doesn't have");
  expect(() => schema.topNodeType.create({}, content)).toThrow("No value supplied");
});

test.each([NaN, Infinity])("%s can't be set, because JSON has no such number", (number) => {
  const { spot, tableCell, paragraph } = schema.nodes;
  const attrs = { id: "s", role: "r", kind: "date" };
  expect(spot.create({ ...attrs, width: 24 }).attrs.width).toBe(24);
  const message = "that the format doesn't have";
  expect(() => spot.create({ ...attrs, width: number })).toThrow(message);
  expect(() => tableCell.create({ colwidth: [number] }, paragraph.create())).toThrow(message);
  const settings = settingsOf(readTemplate(sample("empty")));
  const page = { ...settings.page, margin: number };
  expect(() => schema.topNodeType.create({ ...settings, page }, paragraph.create())).toThrow(message);
});

describe("the tables are those that prosemirror-tables knows", () => {
  test("by their roles", () => {
    const { table, tableRow, tableCell, tableHeader } = schema.nodes;
    const types = { table, row: tableRow, cell: tableCell, header_cell: tableHeader };
    expect(tableNodeTypes(schema)).toEqual(types);
  });

  test("by their size", () => {
    const [table] = find(readTemplate(sample("every-node")), "table");
    const map = table && TableMap.get(table.node);
    expect(map).toMatchObject({ width: 2, height: 2, problems: null });
  });
});

describe("what the editor shows", () => {
  const show = (doc: Node) => {
    const box = document.createElement("div");
    box.append(DOMSerializer.fromSchema(schema).serializeFragment(doc.content));
    return box;
  };

  test("has a class or an attribute for what is set, and never a style", () => {
    const box = show(readTemplate(sample("every-node")));
    expect(box.querySelectorAll("[style], style").length).toBe(0);
    expect(box.querySelector("h1")?.className).toBe("template-heading template-center");
    expect(box.querySelector("h3")?.className).toBe("template-heading template-right");
    expect([...box.querySelectorAll("ol")].map((list) => list.getAttribute("type"))).toEqual([
      ...["a", "1", "A", "i", "I"],
      null,
      null,
    ]);
    expect(box.querySelector("ol")?.getAttribute("start")).toBe("3");
    expect(box.querySelectorAll("th").length).toBe(3);
    expect(box.querySelectorAll("hr").length).toBe(2);
    expect(box.querySelectorAll("div.template-break, div.template-together").length).toBe(2);
  });

  test("names a blank and a spot", () => {
    const box = show(readTemplate(sample("constructor")));
    expect(box.textContent).toBe("By {{constructor}}: {{sign: constructor}}");
    const spot = box.querySelector<HTMLElement>(".template-spot");
    expect({ ...spot?.dataset }).toEqual({ id: "constructor", role: "constructor", kind: "sign" });
  });
});
