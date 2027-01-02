// Puts a blank or a spot into the text.
import { GapCursor } from "prosemirror-gapcursor";
import type { Node } from "prosemirror-model";
import {
  NodeSelection,
  TextSelection,
  type EditorState,
  type Transaction,
} from "prosemirror-state";
import { oneStep } from "./history";
import { schema } from "./schema";

const { paragraph, variable } = schema.nodes;

// In the place of these characters. What is typed next comes after it and looks like the text
// before it.
export function replaceText(state: EditorState, from: number, to: number, node: Node): Transaction {
  const marks = state.storedMarks ?? state.doc.resolve(to).marks();
  // Marks mean nothing on a spot.
  const marked = node.type === variable ? node.mark(marks) : node;
  const tr = state.tr.replaceWith(from, to, marked);
  // Otherwise what was selected would stay a selection, now with the blank in it, and the next
  // character would delete it.
  tr.setSelection(TextSelection.create(tr.doc, from + node.nodeSize));
  return oneStep(tr.ensureMarks(marks));
}

// At the selection, or `null` where there is no text. A selection inside one paragraph is
// replaced, as by typing. From a longer one nothing is deleted.
export function insertAtSelection(state: EditorState, node: Node): Transaction | null {
  const { selection } = state;
  const { $from, $to, $head, from, to, head } = selection;
  if (selection instanceof GapCursor) {
    const tr = state.tr.insert(from, paragraph.create(null, node));
    tr.setSelection(TextSelection.create(tr.doc, from + 1 + node.nodeSize));
    return oneStep(tr.scrollIntoView());
  }
  const isInText = selection instanceof TextSelection || selection instanceof NodeSelection;
  if (!isInText || !$head.parent.inlineContent) return null;
  const [start, end] = $from.sameParent($to) ? [from, to] : [head, head];
  return replaceText(state, start, end, node).scrollIntoView();
}
