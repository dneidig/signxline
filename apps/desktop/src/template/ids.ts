// IDs of blanks, roles and spots. They are also names of properties elsewhere, such as
// `constructor`, so what is kept by ID is a `Map` or a `Set`.

const LONGEST = 64;

export function isId(value: string): boolean {
  return /^[a-z][a-z0-9_]{0,63}$/.test(value);
}

// Letters that don't come apart into a letter and an accent.
const LETTERS = new Map([
  ["ß", "ss"],
  ["æ", "ae"],
  ["œ", "oe"],
  ["ø", "o"],
  ["đ", "d"],
  ["ð", "d"],
  ["þ", "th"],
  ["ł", "l"],
  ["ı", "i"],
]);

// Makes an ID from words: "Client's name" becomes `client_s_name`. Where no letter or digit
// is left of them, as with another script, it is `otherwise`.
export function idFrom(words: string, otherwise: string): string {
  const plain = words
    .normalize("NFKD")
    .toLowerCase()
    .replace(/\p{M}/gu, "")
    .replace(/[^a-z0-9]/gu, (letter) => LETTERS.get(letter) ?? "_")
    .replace(/_+/g, "_")
    .replace(/^_|_$/g, "");
  if (plain === "") return otherwise;
  return (/^[a-z]/.test(plain) ? plain : `n${plain}`).slice(0, LONGEST).replace(/_$/, "");
}

// The ID itself if it is free, else the same with the next free number: `date_2`, `date_3`.
export function freeId(base: string, used: ReadonlySet<string>): string {
  const id = base.slice(0, LONGEST);
  if (!used.has(id)) return id;
  const [, stem = id, digits = "1"] = /^(.+)_(\d{1,9})$/.exec(id) ?? [];
  for (let number = Number(digits) + 1; ; number++) {
    const end = `_${number}`;
    const next = stem.slice(0, LONGEST - end.length) + end;
    if (!used.has(next)) return next;
  }
}

// An ID in words: `client_name` becomes "Client name".
export function labelFrom(id: string): string {
  const words = id.replace(/_+/g, " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}
