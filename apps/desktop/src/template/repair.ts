// Each spot needs its own ID. One that was copied comes with the ID of the other.
import type { Node } from "prosemirror-model";
import { Plugin } from "prosemirror-state";
import { Mapping } from "prosemirror-transform";
import { freeId } from "./ids";
import { schema } from "./schema";

function eachSpot(doc: Node, visit: (id: string, at: number) => void): void {
  doc.descendants((node, at) => {
    if (node.type === schema.nodes.spot) visit(String(node.attrs.id), at);
  });
}

// Gives the copies new IDs, in the same step to undo. The spot that had the ID before keeps it,
// wherever the copy stands. If none had it, as after a cut, the first one keeps it.
export function repairsSpots(): Plugin {
  return new Plugin({
    appendTransaction(transactions, before, { doc, tr }) {
      if (!transactions.some(({ docChanged }) => docChanged)) return null;
      const places = new Map<string, number[]>();
      eachSpot(doc, (id, at) => {
        const same = places.get(id);
        if (same === undefined) places.set(id, [at]);
        else same.push(at);
      });
      const repeated = new Map([...places].filter(([, { length }]) => length > 1));
      if (repeated.size === 0) return null;

      const mapping = new Mapping(transactions.flatMap(({ mapping: { maps } }) => maps));
      const keeps = new Map<string, number>();
      eachSpot(before.doc, (id, at) => {
        const { pos, deletedAfter } = mapping.mapResult(at, 1);
        if (!deletedAfter && repeated.get(id)?.includes(pos)) keeps.set(id, pos);
      });

      const used = new Set(places.keys());
      for (const [id, [first, ...others]] of repeated) {
        const kept = keeps.get(id) ?? first;
        // Goes on from the last one, because looking from the start for each of many copies
        // would take long.
        let free = id;
        for (const at of [first, ...others]) {
          if (at === undefined || at === kept) continue;
          free = freeId(free, used);
          used.add(free);
          tr.setNodeAttribute(at, "id", free);
        }
      }
      return tr;
    },
  });
}
