// The editor's state without a browser.
import type { Command, EditorState, Transaction } from "prosemirror-state";
import { TextSelection } from "prosemirror-state";
import type { EditorView } from "prosemirror-view";
import type { FileNode, Settings } from "../template/format";
import { readTemplate } from "../template/read";
import { createState } from "../template/state";
import type { Unlabelled } from "../template/typing";
import { readText, SAMPLES } from "./template";

export const text = (value: string): FileNode => ({ type: "text", text: value });
export const blank = (id: string): FileNode => ({ type: "variable", attrs: { id } });
export const paragraph = (...content: FileNode[]): FileNode => ({ type: "paragraph", content });
export const spot = (id: string, role = "client", kind = "sign"): FileNode => ({
  type: "spot",
  attrs: { id, role, kind },
});

// An editor that has this template: the empty one with these settings and this text.
export class Editor {
  state: EditorState;
  // What each transaction was, those that plugins added included.
  done: Transaction[] = [];
  unlabelled: Unlabelled[] = [];

  constructor(content: FileNode[], settings: Partial<Settings> = {}) {
    const empty = JSON.parse(readText(SAMPLES, "empty.json")) as object;
    const file = { ...empty, ...settings, body: { type: "doc", content } };
    this.state = createState(readTemplate(JSON.stringify(file)), {
      onNeedsLabel: (one) => void this.unlabelled.push(one),
    });
  }

  dispatch = (tr: Transaction): void => {
    const { state, transactions } = this.state.applyTransaction(tr);
    this.state = state;
    this.done.push(...transactions);
    state.doc.check();
  };

  run(command: Command): boolean {
    const { state } = this;
    const can = command(state);
    const ran = command(state, this.dispatch);
    if (can !== ran) throw new Error("a command says something else when it only asks");
    if (!ran && this.state !== state) throw new Error("a command that can't run did something");
    return ran;
  }

  // Each character as the view hands it on.
  type(typed: string): void {
    for (const character of typed) {
      const { from, to } = this.state.selection;
      const view = {
        composing: false,
        state: this.state,
        dispatch: this.dispatch,
      } as unknown as EditorView;
      const isHandled = this.state.plugins.some((plugin) =>
        plugin.props.handleTextInput?.call(plugin, view, from, to, character, () => this.state.tr),
      );
      if (!isHandled) this.dispatch(this.state.tr.insertText(character, from, to));
    }
  }

  select(from: number, to = from): void {
    this.dispatch(this.state.tr.setSelection(TextSelection.create(this.state.doc, from, to)));
  }

  // The text, with a line for each block.
  get words(): string {
    const { doc } = this.state;
    return doc.textBetween(0, doc.content.size, "\n", ({ type, attrs }) => {
      if (type.name === "variable") return `[${String(attrs.id)}]`;
      return type.name === "spot" ? `<${String(attrs.id)}>` : "\\";
    });
  }
}
