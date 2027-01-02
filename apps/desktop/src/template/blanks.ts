// The blanks of a template: in the file they are its variables.
import type { Node } from "prosemirror-model";
import type { Command } from "prosemirror-state";
import type { Variable } from "./format";
import { freeId, idFrom, labelFrom } from "./ids";
import { insertAtSelection } from "./insert";
import { schema, settingsOf } from "./schema";
import { entry } from "./settings";

// What the panel adds: its ID comes from the label.
export function blankFromLabel(doc: Node, label: string): Variable {
  const used = new Set(settingsOf(doc).variables.map(({ id }) => id));
  return { id: freeId(idFrom(label, "blank"), used), label, type: "text", required: true };
}

// What typing an ID adds.
export function blankFromId(id: string): Variable {
  return { id, label: labelFrom(id), type: "text", required: true };
}

export function insertBlank(id: string): Command {
  return (state, dispatch) => {
    if (entry(state.doc, "variables", id) === undefined) return false;
    const tr = insertAtSelection(state, schema.nodes.variable.create({ id }));
    if (tr === null) return false;
    dispatch?.(tr);
    return true;
  };
}
