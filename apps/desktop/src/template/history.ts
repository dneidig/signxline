// What is one step to undo.
import { closeHistory } from "prosemirror-history";
import { Plugin, PluginKey, type Transaction } from "prosemirror-state";

const ONE_STEP = new PluginKey("oneStep");

// The history joins changes that follow each other within half a second in the same place.
// This one it joins neither with the change before it nor with the next one.
export function oneStep(tr: Transaction): Transaction {
  return closeHistory(tr).setMeta(ONE_STEP, true);
}

// Closes the history after such a step. This has to be the last plugin: what another one adds
// to the step, such as a new ID for a copied spot, belongs to it.
export function closesSteps(): Plugin {
  return new Plugin({
    key: ONE_STEP,
    appendTransaction: (transactions, _before, state) =>
      transactions.some((tr) => tr.getMeta(ONE_STEP) === true) ? closeHistory(state.tr) : null,
  });
}
