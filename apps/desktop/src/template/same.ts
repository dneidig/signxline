// Whether two template files mean the same. Both are what JSON.parse returned. Nothing is
// known of them, so an unknown name counts as a difference like any other.

export interface Options {
  // A width in one cell of a column counts as one in all of its cells.
  columnWidths?: boolean;
}

// A name in a file can be `__proto__` or `constructor`. A map keeps each like any other.
type Fields = Map<string, unknown>;

function fieldsOf(value: unknown): Fields | null {
  if (value instanceof Map) return value as Fields;
  if (typeof value !== "object" || value === null || Array.isArray(value)) return null;
  return new Map(Object.entries(value));
}

function isEqual(a: unknown, b: unknown): boolean {
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((item, index) => isEqual(item, b[index]));
  }
  const first = fieldsOf(a);
  const second = fieldsOf(b);
  if (first === null || second === null) return a === b;
  return (
    first.size === second.size &&
    [...first].every(([name, value]) => second.has(name) && isEqual(value, second.get(name)))
  );
}

const OF_CELLS = ["colwidth", "colspan", "rowspan"];

// The attributes of each node for which the format takes `null` as "not set".
const OPTIONAL = new Map<unknown, readonly string[]>([
  ["paragraph", ["textAlign"]],
  ["heading", ["textAlign"]],
  ["orderedList", ["start", "type"]],
  ["tableCell", OF_CELLS],
  ["tableHeader", OF_CELLS],
  ["spot", ["label", "required", "width"]],
]);

function isUnset(name: string, value: unknown, optional: readonly string[]): boolean {
  if (!optional.includes(name)) return false;
  return value === null || (value === 1 && (name === "colspan" || name === "rowspan"));
}

function isEmptyArray(value: unknown): boolean {
  return Array.isArray(value) && value.length === 0;
}

// The marks in one order.
function sortMarks(marks: readonly unknown[]): unknown[] {
  const nameOf = (mark: unknown) => {
    const name = fieldsOf(mark)?.get("type");
    return typeof name === "string" ? name : "";
  };
  return [...marks].sort((a, b) => Number(nameOf(a) > nameOf(b)) - Number(nameOf(a) < nameOf(b)));
}

// Neighbours with the same marks as one.
function joinTexts(nodes: readonly unknown[]): unknown[] {
  const joined: unknown[] = [];
  for (const node of nodes) {
    const last = fieldsOf(joined[joined.length - 1]);
    const next = fieldsOf(node);
    const [before, text] = [last?.get("text"), next?.get("text")];
    if (
      last?.get("type") === "text" &&
      next?.get("type") === "text" &&
      typeof before === "string" &&
      typeof text === "string" &&
      isEqual(new Map(last).set("text", ""), new Map(next).set("text", ""))
    ) {
      joined[joined.length - 1] = new Map(last).set("text", before + text);
    } else {
      joined.push(node);
    }
  }
  return joined;
}

// Gives each cell without a width the first one that its column has.
function spreadWidths(rows: readonly unknown[]): unknown[] {
  const cellsOf = (row: unknown): unknown[] => {
    const cells = fieldsOf(row)?.get("content");
    return Array.isArray(cells) ? cells : [];
  };
  const widthOf = (cell: unknown) => fieldsOf(fieldsOf(cell)?.get("attrs"))?.get("colwidth");
  const widths: unknown[] = [];
  for (const row of rows) {
    cellsOf(row).forEach((cell, column) => (widths[column] ??= widthOf(cell)));
  }
  return rows.map((row) => {
    const fields = fieldsOf(row);
    if (fields === null) return row;
    const cells = cellsOf(row).map((cell, column) => {
      const cellFields = fieldsOf(cell);
      if (cellFields === null || widths[column] === undefined) return cell;
      const attrs = new Map(fieldsOf(cellFields.get("attrs")) ?? []);
      attrs.set("colwidth", attrs.get("colwidth") ?? widths[column]);
      return new Map(cellFields).set("attrs", attrs);
    });
    return new Map(fields).set("content", cells);
  });
}

// The node in the one form that all nodes with its meaning have.
function plainNode(value: unknown, options: Options): unknown {
  const node = fieldsOf(value);
  if (node === null) return value;
  const type = node.get("type");
  const attrs = fieldsOf(node.get("attrs"));
  const optional = OPTIONAL.get(type);
  if (attrs !== null && optional !== undefined) {
    const set = [...attrs].filter(([name, one]) => !isUnset(name, one, optional));
    if (set.length === 0) node.delete("attrs");
    else node.set("attrs", new Map(set));
  }
  const marks = node.get("marks");
  const takesMarks = type === "text" || type === "variable";
  if (takesMarks && isEmptyArray(marks)) node.delete("marks");
  else if (Array.isArray(marks)) node.set("marks", sortMarks(marks));
  const content = node.get("content");
  if (type === "paragraph" && isEmptyArray(content)) {
    node.delete("content");
  } else if (Array.isArray(content)) {
    const nodes = joinTexts(content.map((child) => plainNode(child, options)));
    node.set("content", type === "table" && options.columnWidths ? spreadWidths(nodes) : nodes);
  }
  return node;
}

function plainFile(value: unknown, options: Options): unknown {
  const file = fieldsOf(value);
  if (file === null) return value;
  if (fieldsOf(file.get("footer"))?.size === 0) file.delete("footer");
  if (file.has("body")) file.set("body", plainNode(file.get("body"), options));
  return file;
}

export function isSame(a: unknown, b: unknown, options: Options = {}): boolean {
  return isEqual(plainFile(a, options), plainFile(b, options));
}
