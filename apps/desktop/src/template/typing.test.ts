import { undoInputRule } from "prosemirror-inputrules";
import { undo } from "prosemirror-history";
import { NodeSelection } from "prosemirror-state";
import { describe, expect, test } from "vitest";
import { blank, Editor, paragraph, spot, text } from "../test/editor";
import { find } from "../test/template";
import { SPOT_KINDS } from "./format";
import { schema, settingsOf } from "./schema";
import { MADE_BLANK } from "./typing";

const CLIENT = { id: "client", name: "Client Ltd." };
const roles = [CLIENT, { id: "b2", name: "Zoë" }];

function editor(...content: Parameters<typeof paragraph>): Editor {
  const made = new Editor([paragraph(...content)], { roles });
  made.select(made.state.doc.content.size - 1);
  return made;
}

const variables = ({ state }: Editor) => settingsOf(state.doc).variables;
const made = ({ done }: Editor) =>
  done.map((tr) => tr.getMeta(MADE_BLANK) as unknown).filter((id) => id !== undefined);

describe("a blank", () => {
  test("typing its ID makes it, as a required text", () => {
    const one = editor(text("For "));
    one.type("{{client_name}}, today");
    expect(one.words).toBe("For [client_name], today");
    expect(variables(one)).toEqual([
      { id: "client_name", label: "Client name", type: "text", required: true },
    ]);
    // The page shows it in the panel then.
    expect(made(one)).toEqual(["client_name"]);
  });

  test("typing the ID of one that is there puts it in and changes nothing of it", () => {
    const one = new Editor([paragraph()], { variables: [{ id: "a", label: "L", type: "date" }] });
    one.select(1);
    one.type("{{ a }}{{a}}");
    expect(one.words).toBe("[a][a]");
    expect(variables(one)).toEqual([{ id: "a", label: "L", type: "date" }]);
    expect(made(one)).toEqual([]);
  });

  test("constructor is one like any other", () => {
    const one = editor();
    one.type("{{constructor}}");
    expect(one.words).toBe("[constructor]");
    expect(variables(one).map(({ label }) => label)).toEqual(["Constructor"]);
  });

  test.each(["{{Client}}", "{{1a}}", "{{a b}}", "{{}}", "{{a-b}}", "{{__proto__}}", "{a}}"])(
    "%s stays as text",
    (typed) => {
      const one = editor();
      one.type(typed);
      expect(one.words).toBe(typed);
      expect(variables(one)).toEqual([]);
    },
  );

  test("braces around another blank stay as text", () => {
    const one = new Editor([paragraph(text("{{a"), blank("b"), text("c}"))], {
      variables: [{ id: "b", label: "B", type: "text" }],
    });
    one.select(one.state.doc.content.size - 1);
    one.type("}");
    expect(one.words).toBe("{{a[b]c}}");
  });

  test("it has the marks of its text, and the text after it too", () => {
    const one = editor();
    one.dispatch(one.state.tr.addStoredMark(schema.marks.bold.create()));
    one.type("{{a}}b");
    const inline = one.state.doc.firstChild?.children ?? [];
    expect(inline.map(({ type, marks }) => [type.name, marks.map((mark) => mark.type.name)]))
      .toEqual([["variable", ["bold"]], ["text", ["bold"]]]);
  });

  test("undo takes away the blank and its definition, and leaves the text without its last brace", () => {
    const one = editor(text("For "));
    one.type("{{client_name}}");
    one.type("x");
    expect(undo(one.state, one.dispatch)).toBe(true);
    expect(one.words).toBe("For [client_name]");
    expect(undo(one.state, one.dispatch)).toBe(true);
    expect(one.words).toBe("For {{client_name}");
    expect(variables(one)).toEqual([]);
  });

  test.each(["{{a}", "{{sign: client}", "{{text: client}"])(
    "%s before a selected rule doesn't count as typed",
    (before) => {
      const one = new Editor([paragraph(text(before)), { type: "horizontalRule" }], { roles });
      const { doc, tr } = one.state;
      one.dispatch(tr.setSelection(NodeSelection.create(doc, doc.content.size - 1)));
      one.type("}");
      expect(one.state.doc.child(0)).toBe(doc.child(0));
      expect(find(one.state.doc, "variable")).toEqual([]);
      expect(one.unlabelled).toEqual([]);
    },
  );

  test("Backspace right after it can bring back the text", () => {
    const one = editor();
    one.type("{{a}}");
    expect(undoInputRule(one.state, one.dispatch)).toBe(true);
    expect(one.words).toBe("{{a}}");
    expect(variables(one)).toEqual([]);
  });
});

describe("a spot", () => {
  test.each(SPOT_KINDS.filter((kind) => kind !== "text" && kind !== "checkbox"))(
    "typing {{%s: client}} puts it in",
    (kind) => {
      const one = editor(text("By "));
      one.type(`{{${kind}: client}}.`);
      expect(one.words).toBe(`By <${kind}_client>.`);
      expect(find(one.state.doc, "spot")[0]?.node.attrs).toEqual({
        id: `${kind}_client`,
        role: "client",
        kind,
        label: null,
        required: null,
        width: null,
      });
      expect(one.unlabelled).toEqual([]);
    },
  );

  test.each(["client", "CLIENT", "Client Ltd.", "client ltd."])(
    "%s is the role by its ID or its name, in any case",
    (role) => {
      const one = editor();
      one.type(`{{sign:${role}}}`);
      expect(one.words).toBe("<sign_client>");
    },
  );

  test("a name with accents is found in both of their forms", () => {
    const one = editor();
    one.type(`{{sign: ${"ZOË".normalize("NFD")}}}`);
    expect(one.words).toBe("<sign_b2>");
  });

  test("the ID comes before another role's name", () => {
    const one = new Editor([paragraph()], {
      roles: [{ id: "a", name: "b" }, { id: "b", name: "a" }],
    });
    one.select(1);
    one.type("{{sign: a}}");
    expect(find(one.state.doc, "spot")[0]?.node.attrs.role).toBe("a");
  });

  test("names that differ in their case only", () => {
    const one = new Editor([paragraph()], {
      roles: [{ id: "a", name: "Buyer" }, { id: "b", name: "BUYER" }],
    });
    one.select(1);
    one.type("{{sign: BUYER}} {{sign: buyer}}");
    expect(one.words).toBe("<sign_b> {{sign: buyer}}");
  });

  test("one name for two roles is nobody's", () => {
    const one = new Editor([paragraph()], {
      roles: [{ id: "a", name: "Buyer" }, { id: "b", name: "Buyer" }],
    });
    one.select(1);
    one.type("{{sign: Buyer}}{{sign: b}}");
    expect(one.words).toBe("{{sign: Buyer}}<sign_b>");
  });

  test.each(["{{sign: nobody}}", "{{seal: client}}", "{{sign: }}", "{{constructor: client}}"])(
    "%s stays as text",
    (typed) => {
      const one = editor();
      one.type(typed);
      expect(one.words).toBe(typed);
      expect(one.unlabelled).toEqual([]);
    },
  );

  test.each(["text", "checkbox"])("%s asks for its label, and the text stays", (kind) => {
    const one = editor(text("a "));
    const typed = `{{${kind}: Client Ltd.}}`;
    one.type(typed);
    expect(one.words).toBe(`a ${typed}`);
    expect(one.unlabelled).toEqual([{ kind, role: "client", from: 3, to: 3 + typed.length }]);
    expect(one.state.doc.textBetween(3, 3 + typed.length)).toBe(typed);
  });

  test("a second one gets the next number", () => {
    const one = editor(spot("sign_client"));
    one.type("{{sign: client}}{{sign: client}}");
    expect(one.words).toBe("<sign_client><sign_client_2><sign_client_3>");
  });

  test("constructor can be a role", () => {
    const one = new Editor([paragraph()], { roles: [{ id: "constructor", name: "constructor" }] });
    one.select(1);
    one.type("{{sign: Constructor}}");
    expect(one.words).toBe("<sign_constructor>");
  });
});
