// From the template's file to the editor's document.
import type { Node } from "prosemirror-model";
import type { FileNode, Settings } from "./format";
import { isSame } from "./same";
import { schema } from "./schema";
import { writeTemplate } from "./write";

// The editor would lose something of this template. It says no more than that, because the
// reason could quote the template.
export class CannotRead extends Error {
  override name = "CannotRead";

  constructor() {
    super("the editor can't hold this template");
  }
}

// Takes out what means "not set". ProseMirror would keep a `null`, and with one as its
// `colspan` a table counts as empty.
function clean(node: FileNode): FileNode {
  const attrs = Object.entries(node.attrs ?? {}).filter(
    ([name, value]) => value !== null && name !== "colspan" && name !== "rowspan",
  );
  return { ...node, attrs: Object.fromEntries(attrs), content: node.content?.map(clean) };
}

// ProseMirror drops an attribute that the schema doesn't have, and doesn't look at the rules
// for the content, both without a word. So the document is checked, written again and
// compared with what was read.
export function readTemplate(text: string): Node {
  try {
    const file = JSON.parse(text) as Settings & { body: FileNode };
    const { title, language, page, roles, variables, notice, sources, footer, body } = file;
    const attrs = { title, language, page, roles, variables, notice, sources, footer };
    const doc = schema.nodeFromJSON({ ...clean(body), attrs });
    doc.check();
    if (isSame(file, JSON.parse(writeTemplate(doc)))) return doc;
  } catch {
    // What was thrown can quote the template too.
  }
  throw new CannotRead();
}
