// Where somebody signs or fills something in.
import type { Node } from "prosemirror-model";
import { Selection, type Command } from "prosemirror-state";
import { strings } from "../strings";
import type { SpotKind } from "./format";
import { oneStep } from "./history";
import { freeId, isId } from "./ids";
import { insertAtSelection } from "./insert";
import { schema } from "./schema";
import { entry } from "./settings";

const { keepTogether, paragraph, spot } = schema.nodes;

export interface NewSpot {
  readonly kind: SpotKind;
  // The ID of a role.
  readonly role: string;
  readonly label?: string;
}

// `null` is "not set".
export interface SpotSettings {
  readonly id: string;
  readonly role: string;
  readonly label: string | null;
  readonly required: boolean | null;
  readonly width: number | null;
}

export function needsLabel(kind: SpotKind): boolean {
  return kind === "text" || kind === "checkbox";
}

// Where each spot is, by its ID.
function spotsOf(doc: Node): Map<string, number> {
  const places = new Map<string, number>();
  doc.descendants((node, at) => {
    if (node.type === spot) places.set(String(node.attrs.id), at);
  });
  return places;
}

// With an ID that no spot of the document has: `sign_client`, then `sign_client_2`.
export function createSpot(doc: Node, { kind, role, label }: NewSpot): Node {
  const used = new Set(spotsOf(doc).keys());
  return spot.create({ id: freeId(`${kind}_${role}`, used), role, kind, label });
}

export function insertSpot(added: NewSpot): Command {
  return (state, dispatch) => {
    if (entry(state.doc, "roles", added.role) === undefined) return false;
    if (needsLabel(added.kind) && !added.label) return false;
    const tr = insertAtSelection(state, createSpot(state.doc, added));
    if (tr === null) return false;
    dispatch?.(tr);
    return true;
  };
}

// Changes the spot with this ID. It can't get the ID of another one, or lose a label that it
// needs.
export function changeSpot(id: string, changed: Partial<SpotSettings>): Command {
  return (state, dispatch) => {
    const places = spotsOf(state.doc);
    const at = places.get(id);
    if (at === undefined) return false;
    const { id: newId = id, role, label } = changed;
    if (newId !== id && (!isId(newId) || places.has(newId))) return false;
    if (role !== undefined && entry(state.doc, "roles", role) === undefined) return false;
    const { tr } = state;
    const now = state.doc.nodeAt(at)?.attrs;
    if (label !== undefined && !label && needsLabel(now?.kind as SpotKind)) return false;
    for (const [name, value] of Object.entries(changed)) {
      if (value !== undefined && value !== now?.[name]) tr.setNodeAttribute(at, name, value);
    }
    if (!tr.docChanged) return false;
    dispatch?.(oneStep(tr));
    return true;
  };
}

// A signature, a name and a date for this role, which stay on one page. The format has such a
// block only between the others, never in a list or a table. So it comes after the one that the
// selection is in, and deletes nothing.
export function signatureBlock(id: string): Command {
  return (state, dispatch) => {
    const role = entry(state.doc, "roles", id);
    if (role === undefined) return false;
    const { $to, to } = state.selection;
    const line = (words: string, kind: SpotKind) =>
      paragraph.create(null, [
        schema.text(`${words} `),
        createSpot(state.doc, { kind, role: id }),
      ]);
    const { signature, name, date } = strings.template.signatureBlock;
    const block = keepTogether.create(null, [
      paragraph.create(null, role.name === "" ? null : schema.text(role.name)),
      line(signature, "sign"),
      line(name, "name"),
      line(date, "date"),
    ]);
    const at = $to.depth === 0 ? to : $to.after(1);
    const tr = state.tr.insert(at, block);
    // The end of its last line, so that it is in view.
    tr.setSelection(Selection.near(tr.doc.resolve(at + block.nodeSize - 1), -1));
    dispatch?.(oneStep(tr.scrollIntoView()));
    return true;
  };
}
