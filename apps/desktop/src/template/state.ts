// The state of the editor: the document and what watches over it.
import { gapCursor } from "prosemirror-gapcursor";
import { history } from "prosemirror-history";
import type { Node } from "prosemirror-model";
import { EditorState } from "prosemirror-state";
import { tableEditing } from "prosemirror-tables";
import { closesSteps } from "./history";
import { repairsSpots } from "./repair";
import { typingRules, type TypingOptions } from "./typing";

// How far back one can undo.
export const STEPS = 500;

export function createState(doc: Node, options: TypingOptions): EditorState {
  return EditorState.create({
    doc,
    plugins: [
      typingRules(options),
      history({ depth: STEPS }),
      gapCursor(),
      tableEditing(),
      repairsSpots(),
      // The last one, see there.
      closesSteps(),
    ],
  });
}
