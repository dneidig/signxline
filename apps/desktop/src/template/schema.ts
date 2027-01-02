// What the editor can hold: one node or mark for each of the format, with its name, its
// attributes and its rules for the content (docs/template-format).
import { Schema, type AttributeSpec, type Node, type NodeSpec } from "prosemirror-model";
import {
  ALIGNMENTS,
  NUMBERINGS,
  SPOT_KINDS,
  VARIABLE_TYPES,
  type Settings,
} from "./format";

// A check throws if the value isn't allowed. These go by what the editor itself relies on.
// The types are checked, and the values of the closed lists except a blank's `format`, whose
// list depends on its type. That, lengths, ranges and references are up to the app: what
// breaks them is shown as a problem, and a page that is loaded again has to read such a
// document too.
type Check = (value: unknown) => void;

function check(isAllowed: (value: unknown) => boolean): Check {
  return (value) => {
    // Without the value, which is part of somebody's template.
    if (!isAllowed(value)) throw new RangeError("a value that the format doesn't have");
  };
}

function isOneOf(values: readonly unknown[]): (value: unknown) => boolean {
  return (value) => values.includes(value);
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isText(value: unknown): value is string {
  return typeof value === "string";
}

// JSON writes any other number as `null`.
function isNumber(value: unknown): value is number {
  return Number.isFinite(value);
}

function isBoolean(value: unknown): value is boolean {
  return typeof value === "boolean";
}

// For a field that can be missing. Unlike in a node, `null` isn't allowed there.
function isNoneOr(isAllowed: (value: unknown) => boolean): (value: unknown) => boolean {
  return (value) => value === undefined || isAllowed(value);
}

function isPage(value: unknown): boolean {
  return (
    isObject(value) &&
    isOneOf(["letter", "a4"])(value.size) &&
    isNoneOr(isOneOf(["serif", "sans"]))(value.font) &&
    isNoneOr(isNumber)(value.margin) &&
    isNoneOr(isNumber)(value.fontSize)
  );
}

function isListOf(isItem: (item: Record<string, unknown>) => boolean) {
  return (value: unknown) =>
    Array.isArray(value) && value.every((item) => isObject(item) && isItem(item));
}

function isVariable(variable: Record<string, unknown>): boolean {
  const { id, label, help, type, required, options, format } = variable;
  const hasOptions = Array.isArray(options) && options.every(isText);
  return (
    isText(id) &&
    isText(label) &&
    isNoneOr(isText)(help) &&
    isNoneOr(isBoolean)(required) &&
    isNoneOr(isText)(variable.default) &&
    isNoneOr(isText)(format) &&
    isOneOf(VARIABLE_TYPES)(type) &&
    (type === "choice" ? hasOptions : options === undefined)
  );
}

function isSource({ title, author, url, licence, changes }: Record<string, unknown>): boolean {
  return [title, author, url, licence].every(isText) && isNoneOr(isText)(changes);
}

function isFooter(value: unknown): boolean {
  return isObject(value) && isNoneOr(isBoolean)(value.pageNumbers);
}

function needed(isAllowed: (value: unknown) => boolean): AttributeSpec {
  return { validate: check(isAllowed) };
}

// `null` is "not set". It is never written.
function optional(isAllowed: (value: unknown) => boolean): AttributeSpec {
  return { default: null, validate: check((value) => value === null || isAllowed(value)) };
}

const textAlign = optional(isOneOf(ALIGNMENTS));

// By a class, because the content policy has no say in that.
function aligned(node: Node, name: string): Record<string, string> {
  const alignment: unknown = node.attrs.textAlign;
  return { class: alignment === null ? name : `${name} template-${String(alignment)}` };
}

function cell(tag: "td" | "th", tableRole: "cell" | "header_cell"): NodeSpec {
  return {
    content: "(paragraph | bulletList | orderedList)+",
    attrs: {
      // The column's share of the width, as the only number in an array.
      colwidth: optional(
        (value) => Array.isArray(value) && value.length === 1 && isNumber(value[0]),
      ),
      // prosemirror-tables needs these two. The format has no other value than 1, so they
      // are neither read nor written.
      colspan: { default: 1, validate: check((value) => value === 1) },
      rowspan: { default: 1, validate: check((value) => value === 1) },
    },
    isolating: true,
    tableRole,
    toDOM: () => [tag, { class: "template-cell" }, 0],
  };
}

// What makes a new block where one is needed is the first that fits, so a paragraph is the
// first of its group.
export const schema = new Schema({
  topNode: "doc",
  nodes: {
    doc: {
      content: "(block | keepTogether | pageBreak)+",
      // Those without a default have none on purpose. Otherwise a root that somebody makes
      // without them would quietly have other settings.
      attrs: {
        title: needed(isText),
        language: needed(isText),
        page: needed(isPage),
        roles: needed(isListOf(({ id, name }) => isText(id) && isText(name))),
        variables: needed(isListOf(isVariable)),
        notice: optional(isText),
        sources: optional(isListOf(isSource)),
        footer: optional(isFooter),
      },
    },
    paragraph: {
      group: "block",
      content: "inline*",
      attrs: { textAlign },
      toDOM: (node) => ["p", aligned(node, "template-paragraph"), 0],
    },
    heading: {
      group: "block",
      // The format refuses an empty one. But whoever begins one has it for a moment.
      content: "inline*",
      attrs: { level: needed(isOneOf([1, 2, 3])), textAlign },
      defining: true,
      toDOM: (node) => [`h${String(node.attrs.level)}`, aligned(node, "template-heading"), 0],
    },
    bulletList: {
      group: "block",
      content: "listItem+",
      toDOM: () => ["ul", { class: "template-list" }, 0],
    },
    orderedList: {
      group: "block",
      content: "listItem+",
      attrs: {
        start: optional(isNumber),
        type: optional(isOneOf(NUMBERINGS)),
      },
      // ProseMirror leaves out an attribute that is `null`.
      toDOM: ({ attrs: { start, type } }) => ["ol", { class: "template-list", start, type }, 0],
    },
    listItem: {
      content: "paragraph (paragraph | bulletList | orderedList)*",
      defining: true,
      toDOM: () => ["li", { class: "template-item" }, 0],
    },
    table: {
      group: "block",
      content: "tableRow+",
      isolating: true,
      tableRole: "table",
      toDOM: () => ["table", { class: "template-table" }, ["tbody", 0]],
    },
    tableRow: {
      // At most 12, which the commands and a paste see to. If it stood here, ProseMirror
      // would cut a longer row in two without a word.
      content: "(tableCell | tableHeader)+",
      tableRole: "row",
      toDOM: () => ["tr", 0],
    },
    tableCell: cell("td", "cell"),
    tableHeader: cell("th", "header_cell"),
    horizontalRule: {
      group: "block",
      toDOM: () => ["hr", { class: "template-rule" }],
    },
    keepTogether: {
      content: "block+",
      toDOM: () => ["div", { class: "template-together" }, 0],
    },
    pageBreak: {
      toDOM: () => ["div", { class: "template-break" }],
    },
    text: { group: "inline" },
    hardBreak: {
      group: "inline",
      inline: true,
      selectable: false,
      linebreakReplacement: true,
      toDOM: () => ["br"],
    },
    variable: {
      group: "inline",
      inline: true,
      attrs: { id: needed(isText) },
      toDOM: ({ attrs: { id } }) => ["span", { class: "template-blank", "data-id": id }, `{{${id}}}`],
    },
    spot: {
      group: "inline",
      inline: true,
      attrs: {
        id: needed(isText),
        role: needed(isText),
        kind: needed(isOneOf(SPOT_KINDS)),
        label: optional(isText),
        required: optional(isBoolean),
        width: optional(isNumber),
      },
      toDOM: ({ attrs: { id, role, kind } }) => [
        "span",
        { class: "template-spot", "data-id": id, "data-role": role, "data-kind": kind },
        `{{${kind}: ${role}}}`,
      ],
    },
  },
  marks: {
    bold: { toDOM: () => ["strong", 0] },
    italic: { toDOM: () => ["em", 0] },
    underline: { toDOM: () => ["u", 0] },
  },
});

// The settings of the template, which are the attributes of its root.
export function settingsOf(doc: Node): Settings {
  return doc.attrs as unknown as Settings;
}
