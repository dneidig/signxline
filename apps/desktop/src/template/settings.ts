// Changes of the template's settings. They are attributes of the document's root, so the
// history undoes them together with the text.
import type { Node } from "prosemirror-model";
import type { Command, Transaction } from "prosemirror-state";
import type { Role, Settings, Variable } from "./format";
import { oneStep } from "./history";
import { isId } from "./ids";
import { schema, settingsOf } from "./schema";

const { spot, variable } = schema.nodes;

// The two settings that the text refers to.
interface Entries {
  roles: Role;
  variables: Variable;
}
export type List = keyof Entries;

// The document gets a copy. Otherwise whoever goes on working with the object would change the
// document and its history without a step.
function setAttribute(tr: Transaction, name: keyof Settings, value: unknown): Transaction {
  return tr.setDocAttribute(name, JSON.parse(JSON.stringify(value)));
}

// Sets one of the other settings. It does nothing if the value is the same.
export function set<Name extends Exclude<keyof Settings, List>>(
  name: Name,
  value: Settings[Name],
): Command {
  return (state, dispatch) => {
    if (JSON.stringify(settingsOf(state.doc)[name]) === JSON.stringify(value)) return false;
    dispatch?.(oneStep(setAttribute(state.tr, name, value)));
    return true;
  };
}

function entriesOf<L extends List>(doc: Node, list: L): readonly Entries[L][] {
  return settingsOf(doc)[list] as readonly Entries[L][];
}

export function entry<L extends List>(doc: Node, list: L, id: string): Entries[L] | undefined {
  return entriesOf(doc, list).find((one) => one.id === id);
}

// Where the text has this blank, or a spot for this role.
function places(doc: Node, list: List, id: string): number[] {
  const found: number[] = [];
  doc.descendants((node, at) => {
    const isPlace =
      list === "variables"
        ? node.type === variable && node.attrs.id === id
        : node.type === spot && node.attrs.role === id;
    if (isPlace) found.push(at);
  });
  return found;
}

// How often the text uses it, for the question before it is deleted.
export function uses(doc: Node, list: List, id: string): number {
  return places(doc, list, id).length;
}

// The commands below can't run with an ID that isn't there, or with a new one that the format
// doesn't allow or that another entry has, or if they would change nothing.

export function add<L extends List>(list: L, added: Entries[L]): Command {
  return (state, dispatch) => {
    if (!isId(added.id) || entry(state.doc, list, added.id) !== undefined) return false;
    const entries = [...entriesOf(state.doc, list), added];
    dispatch?.(oneStep(setAttribute(state.tr, list, entries)));
    return true;
  };
}

// Puts `changed` in the place of the entry. If it has another ID, the text gets it too.
export function change<L extends List>(list: L, id: string, changed: Entries[L]): Command {
  return (state, dispatch) => {
    const entries = entriesOf(state.doc, list);
    const isRenamed = changed.id !== id;
    const now = entry(state.doc, list, id);
    if (now === undefined || JSON.stringify(now) === JSON.stringify(changed)) return false;
    if (isRenamed && (!isId(changed.id) || entry(state.doc, list, changed.id) !== undefined)) {
      return false;
    }
    const { tr } = state;
    if (isRenamed) {
      const attribute = list === "variables" ? "id" : "role";
      for (const at of places(state.doc, list, id)) tr.setNodeAttribute(at, attribute, changed.id);
    }
    setAttribute(
      tr,
      list,
      entries.map((one) => (one.id === id ? changed : one)),
    );
    dispatch?.(oneStep(tr));
    return true;
  };
}

// Moves the entry to this place in the list, counted without it.
export function move(list: List, id: string, to: number): Command {
  return (state, dispatch) => {
    const entries: readonly (Role | Variable)[] = entriesOf(state.doc, list);
    const from = entries.findIndex((one) => one.id === id);
    const moved = entries[from];
    if (moved === undefined || to === from || to < 0 || to >= entries.length) return false;
    const others = entries.filter((one) => one !== moved);
    const order = [...others.slice(0, to), moved, ...others.slice(to)];
    dispatch?.(oneStep(setAttribute(state.tr, list, order)));
    return true;
  };
}

// Deletes the entry and its places in the text. A paragraph that is empty then stays.
export function remove(list: List, id: string): Command {
  return (state, dispatch) => {
    const entries: readonly (Role | Variable)[] = entriesOf(state.doc, list);
    if (!entries.some((one) => one.id === id)) return false;
    const { tr } = state;
    // From the end, so that the places before stay where they are.
    for (const at of places(state.doc, list, id).reverse()) tr.delete(at, at + 1);
    setAttribute(
      tr,
      list,
      entries.filter((one) => one.id !== id),
    );
    dispatch?.(oneStep(tr));
    return true;
  };
}
