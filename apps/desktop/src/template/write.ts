// From the editor's document to the template's file.
import type { Node } from "prosemirror-model";
import { FORMAT, VERSION, type FileNode, type Settings } from "./format";
import { schema, settingsOf } from "./schema";

const { heading, paragraph, text, variable } = schema.nodes;

// Keeps the order of the format's own example, whoever made the object.
function inOrder<T extends object>(value: T, names: readonly (keyof T & string)[]) {
  return Object.fromEntries(names.map((name) => [name, value[name]]));
}

function writeSettings(settings: Settings): Record<string, unknown> {
  const { title, language, page, roles, variables, notice, sources, footer } = settings;
  return {
    title,
    language,
    page: inOrder(page, ["size", "font", "margin", "fontSize"]),
    roles: roles.map((role) => inOrder(role, ["id", "name"])),
    variables: variables.map((one) =>
      inOrder(one, ["id", "label", "help", "type", "required", "default", "options", "format"]),
    ),
    notice: notice ?? undefined,
    sources: sources?.map((source) =>
      inOrder(source, ["title", "author", "url", "licence", "changes"]),
    ),
    footer: footer?.pageNumbers === undefined ? undefined : inOrder(footer, ["pageNumbers"]),
  };
}

// Only what is set.
function writeAttributes(node: Node): Record<string, unknown> | undefined {
  const set = Object.entries(node.attrs).filter(
    ([name, value]) => value !== null && name !== "colspan" && name !== "rowspan",
  );
  return set.length === 0 ? undefined : Object.fromEntries(set);
}

function writeNode(node: Node): FileNode {
  if (node.type === heading && node.childCount === 0) {
    // The format has no empty heading.
    return writeNode(paragraph.create({ textAlign: node.attrs.textAlign }));
  }
  // ProseMirror also marks a spot or a line break inside a selection. Marks mean nothing
  // there, and the format refuses them.
  const marks = node.type === text || node.type === variable ? node.marks : [];
  return {
    type: node.type.name,
    attrs: writeAttributes(node),
    marks: marks.length === 0 ? undefined : marks.map((mark) => ({ type: mark.type.name })),
    content: node.childCount === 0 ? undefined : node.children.map(writeNode),
    text: node.text,
  };
}

// JSON leaves out what is undefined.
export function writeTemplate(doc: Node): string {
  return JSON.stringify({
    format: FORMAT,
    version: VERSION,
    ...writeSettings(settingsOf(doc)),
    body: { type: doc.type.name, content: doc.children.map(writeNode) },
  });
}
