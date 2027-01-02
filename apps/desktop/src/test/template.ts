// The template files that the tests read.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { Node } from "prosemirror-model";

const REPOSITORY = join(import.meta.dirname, "../../../..");
export const SAMPLES = join(import.meta.dirname, "../template/samples");
// What the editor writes for each sample. A Rust test reads these files too.
export const WRITTEN = join(SAMPLES, "written");

export function readText(...path: string[]): string {
  return readFileSync(join(...path), "utf8");
}

export function jsonNames(folder: string): string[] {
  return readdirSync(folder)
    .filter((name) => name.endsWith(".json"))
    .sort();
}

// The starter agreements and the example of the format, by name.
export function agreements(): [name: string, text: string][] {
  const templates = join(REPOSITORY, "templates");
  const format = join(REPOSITORY, "docs/template-format");
  return [
    ...jsonNames(templates).map((name): [string, string] => [name, readText(templates, name)]),
    ["example.sxl.json", readText(format, "example.sxl.json")],
  ];
}

export function formatSchema(): unknown {
  return JSON.parse(readText(REPOSITORY, "docs/template-format/v1.schema.json"));
}

// Each node in the document with this type's name, and where it is.
export function find(doc: Node, type: string): { node: Node; at: number }[] {
  const found: { node: Node; at: number }[] = [];
  doc.descendants((node, at) => void (node.type.name === type && found.push({ node, at })));
  return found;
}
