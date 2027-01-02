// A template file, as docs/template-format/v1.schema.json describes it. An attribute that
// isn't set is left out.

export const FORMAT = "signxline-template";
export const VERSION = 1;

export const ALIGNMENTS = ["left", "center", "right"] as const;
export const NUMBERINGS = ["1", "a", "A", "i", "I"] as const;
export const SPOT_KINDS = [
  "sign",
  "initial",
  "date",
  "name",
  "title",
  "company",
  "email",
  "text",
  "checkbox",
] as const;
export const VARIABLE_TYPES = ["text", "multiline", "date", "number", "choice"] as const;

export type Alignment = (typeof ALIGNMENTS)[number];
export type Numbering = (typeof NUMBERINGS)[number];
export type SpotKind = (typeof SPOT_KINDS)[number];
export type VariableType = (typeof VARIABLE_TYPES)[number];

export interface Page {
  readonly size: "letter" | "a4";
  readonly font?: "serif" | "sans";
  // Both in points.
  readonly margin?: number;
  readonly fontSize?: number;
}

export interface Role {
  readonly id: string;
  readonly name: string;
}

export interface Variable {
  readonly id: string;
  readonly label: string;
  readonly help?: string;
  readonly type: VariableType;
  readonly required?: boolean;
  readonly default?: string;
  // Only for a choice.
  readonly options?: readonly string[];
  // Only for a date or a number.
  readonly format?: string;
}

export interface Source {
  readonly title: string;
  readonly author: string;
  readonly url: string;
  readonly licence: string;
  readonly changes?: string;
}

export interface Footer {
  readonly pageNumbers?: boolean;
}

// Everything of the file but its format, its version and its body. In the editor, these are
// the attributes of the root.
export interface Settings {
  readonly title: string;
  readonly language: string;
  readonly page: Page;
  readonly roles: readonly Role[];
  readonly variables: readonly Variable[];
  readonly notice: string | null;
  readonly sources: readonly Source[] | null;
  readonly footer: Footer | null;
}

// A node of the body.
export interface FileNode {
  type: string;
  attrs?: Record<string, unknown>;
  marks?: { type: string }[];
  content?: FileNode[];
  text?: string;
}
