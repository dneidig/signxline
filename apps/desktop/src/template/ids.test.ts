import { expect, test } from "vitest";
import { freeId, idFrom, isId, labelFrom } from "./ids";

const LONG = "a".repeat(64);

test.each(["a", "client_name", "a1_", "constructor", LONG])("%s is an ID", (id) => {
  expect(isId(id)).toBe(true);
});

test.each(["", "1a", "_a", "A", "a-b", "a b", "ä", "a\n", "__proto__", `${LONG}a`])(
  "%j is no ID",
  (id) => {
    expect(isId(id)).toBe(false);
  },
);

test.each([
  ["Client", "client"],
  ["Client's name", "client_s_name"],
  ["  Date of – the 1st payment!", "date_of_the_1st_payment"],
  ["Prénom (à côté)", "prenom_a_cote"],
  ["Straße Ærø Łódź", "strasse_aero_lodz"],
  ["İstanbul ılık", "istanbul_ilik"],
  ["2nd party", "n2nd_party"],
  ["Invoice №", "invoice_no"],
  ["__proto__", "proto"],
  ["Имя 2", "n2"],
  ["Имя", "blank"],
  ["😀", "blank"],
  ["", "blank"],
  ["a".repeat(70), LONG],
  [`${"a".repeat(63)} b`, "a".repeat(63)],
])("%j makes the ID %s", (words, id) => {
  expect(idFrom(words, "blank")).toBe(id);
  expect(isId(id)).toBe(true);
});

test.each([
  ["sign_client", [], "sign_client"],
  ["sign_client", ["sign_client"], "sign_client_2"],
  ["sign_client", ["sign_client", "sign_client_2"], "sign_client_3"],
  // A copy of the second one.
  ["sign_client_2", ["sign_client", "sign_client_2"], "sign_client_3"],
  ["a_2b", ["a_2b"], "a_2b_2"],
  ["a_1234567890", ["a_1234567890"], "a_1234567890_2"],
  ["constructor", [], "constructor"],
  ["constructor", ["constructor"], "constructor_2"],
  [LONG, [LONG], `${"a".repeat(62)}_2`],
  [`${LONG}bc`, [], LONG],
])("%s beside %j becomes %s", (base, used, id) => {
  expect(freeId(base, new Set(used))).toBe(id);
  expect(isId(id)).toBe(true);
});

test.each([
  ["client_name", "Client name"],
  ["a__b_", "A b"],
  ["constructor", "Constructor"],
])("%s in words is %j", (id, label) => {
  expect(labelFrom(id)).toBe(label);
});
