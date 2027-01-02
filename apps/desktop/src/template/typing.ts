// What becomes a blank or a spot while it is typed: {{client_name}} and {{sign: client}}.
import type { Node } from "prosemirror-model";
import { InputRule, inputRules } from "prosemirror-inputrules";
import type { Plugin } from "prosemirror-state";
import { blankFromId } from "./blanks";
import { SPOT_KINDS, type SpotKind } from "./format";
import { isId } from "./ids";
import { replaceText } from "./insert";
import { schema, settingsOf } from "./schema";
import { entry } from "./settings";
import { createSpot, needsLabel } from "./spots";

// A spot that has to have a label, which nobody can type in braces.
export interface Unlabelled {
  readonly kind: SpotKind;
  readonly role: string;
  // Where its text stands when the last character is in the document too.
  readonly from: number;
  readonly to: number;
}

export interface TypingOptions {
  // The text stays as it is until somebody gives the label.
  readonly onNeedsLabel: (spot: Unlabelled) => void;
}

// A transaction that made a new blank has the blank's ID under this name.
export const MADE_BLANK = "madeBlank";

function folded(name: string): string {
  return name.normalize("NFC").toLowerCase();
}

// A role's ID, or else its name. `undefined` also if several roles have that name, because
// nobody can say who of them would have to sign. In the same case comes before any case.
function findRole(doc: Node, words: string): string | undefined {
  const { roles } = settingsOf(doc);
  const wanted = folded(words);
  const byId = roles.find(({ id }) => id === wanted);
  if (byId !== undefined) return byId.id;
  const inAnyCase = roles.filter(({ name }) => folded(name.trim()) === wanted);
  const inSameCase = inAnyCase.filter(({ name }) => name.trim() === words);
  const [found, ...others] = inSameCase.length > 0 ? inSameCase : inAnyCase;
  return others.length === 0 ? found?.id : undefined;
}

// With a whole block selected, the rules would get the text of all blocks as one, and
// positions that don't fit it.
function isInText(doc: Node, at: number): boolean {
  return doc.resolve(at).parent.inlineContent;
}

export function typingRules({ onNeedsLabel }: TypingOptions): Plugin {
  const blank = new InputRule(/\{\{([^{}:]+)\}\}$/, (state, match, from, to) => {
    const id = (match[1] ?? "").trim();
    if (!isInText(state.doc, to) || !isId(id)) return null;
    const tr = replaceText(state, from, to, schema.nodes.variable.create({ id }));
    if (entry(state.doc, "variables", id) === undefined) {
      const { variables } = settingsOf(state.doc);
      tr.setDocAttribute("variables", [...variables, blankFromId(id)]).setMeta(MADE_BLANK, id);
    }
    return tr;
  });
  const spot = new InputRule(/\{\{([^{}:]+):([^{}]+)\}\}$/, (state, match, from, to) => {
    if (!isInText(state.doc, to)) return null;
    const [all, before = "", after = ""] = match;
    const kind = SPOT_KINDS.find((name) => name === before.trim());
    const role = findRole(state.doc, after.trim());
    if (kind === undefined || role === undefined) return null;
    if (needsLabel(kind)) {
      onNeedsLabel({ kind, role, from, to: from + all.length });
      return null;
    }
    return replaceText(state, from, to, createSpot(state.doc, { kind, role }));
  });
  return inputRules({ rules: [blank, spot] });
}
