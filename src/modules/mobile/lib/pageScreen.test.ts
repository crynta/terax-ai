import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";

type Option = {
  label: string;
  detail: string;
  number: number | null;
  checked: boolean | null;
  typed: boolean;
};
type Choices = { options: Option[]; selected: number } | null;
type Helpers = {
  lineKinds(lines: string[]): string[];
  choices(text: string): Choices;
  question(text: string): string;
  keysFor(from: number, to: number, enter?: boolean): string[];
  wrapRows(lines: string[], kinds: string[] | null, cols: number): Row[];
  slices(
    text: string,
    runs: number[] | null,
    start: number,
    end: number,
  ): [string, number][];
};
type Row = {
  lead: string;
  body: string;
  tail: string;
  rule: boolean;
  kind: string;
  src: {
    lead: [number, number, number] | null;
    body: ([number, number, number] | " ")[];
    tail: [number, number, number] | null;
  };
};

// The phone page's own file, run as the browser runs it: a plain script on the global object.
function load(): Helpers {
  const source = readFileSync(
    new URL(
      "../../../../src-tauri/src/modules/mobile/page/screen.js",
      import.meta.url,
    ),
    "utf8",
  );
  const sandbox: { TeraxScreen?: Helpers } = {};
  runInNewContext(source, sandbox);
  if (!sandbox.TeraxScreen) throw new Error("screen.js did not load");
  return sandbox.TeraxScreen;
}

const screen = load();
// Results come from another realm, so compare them as plain data.
const plain = <T>(value: T): T => JSON.parse(JSON.stringify(value));
const labels = (text: string) => {
  const found = screen.choices(text);
  return (
    found &&
    plain({
      options: found.options.map((option) => option.label),
      selected: found.selected,
    })
  );
};

describe("choices", () => {
  it("reads Claude's permission menu", () => {
    const text = [
      "Bash command",
      "  pnpm lint",
      "",
      " Do you want to proceed?",
      " ❯ 1. Yes",
      "   2. Yes, and don't ask again for pnpm lint commands",
      "   3. No, and tell Claude what to do differently (esc)",
      "",
    ].join("\n");
    expect(labels(text)).toEqual({
      options: [
        "Yes",
        "Yes, and don't ask again for pnpm lint commands",
        "No, and tell Claude what to do differently",
      ],
      selected: 0,
    });
  });

  it("reads Codex's approval menu with its shortcut hints and a moved pointer", () => {
    const text = [
      "Would you like to run the following command?",
      "  $ cargo test",
      "  1. Yes, proceed (y)",
      "› 2. Yes, and don't ask again for this command (a)",
      "  3. No, and tell Codex what to do differently (esc)",
    ].join("\n");
    expect(labels(text)).toEqual({
      options: [
        "Yes, proceed",
        "Yes, and don't ask again for this command",
        "No, and tell Codex what to do differently",
      ],
      selected: 1,
    });
  });

  it("reads a menu drawn inside a box", () => {
    const text = [
      "│ Do you want to make this edit?          │",
      "│ ❯ 1. Yes                                │",
      "│   2. No                                 │",
      "╰─────────────────────────────────────────╯",
    ].join("\n");
    expect(labels(text)?.options).toEqual(["Yes", "No"]);
  });

  it("ignores numbered output without a pointer, far from the bottom, or out of order", () => {
    expect(screen.choices("Steps:\n1. Build\n2. Test\n3. Ship\n")).toBeNull();
    const old = ["❯ 1. Yes", "  2. No", ...Array(12).fill("output")].join("\n");
    expect(screen.choices(old)).toBeNull();
    expect(screen.choices("❯ 1. Yes\n  3. No")).toBeNull();
    expect(screen.choices("❯ 1. Only one")).toBeNull();
  });

  // The screens below are Claude Code 2.1 question menus captured from a real terminal.
  it("reads a question with a description under each option", () => {
    const text = [
      " ☐ Colour",
      "",
      "Which colour should the button be?",
      "",
      "❯ 1. Red",
      "     A bold, high-energy red that draws strong attention to the button.",
      "  2. Green",
      "     A fresh green that signals success or a positive, go-ahead action.",
      "  3. Type something.",
      "─────────────────────────────────────────────",
      "  4. Chat about this",
      "",
      "Enter to select · ↑/↓ to navigate · Esc to cancel",
    ].join("\n");
    const found = plain(screen.choices(text));
    expect(found?.selected).toBe(0);
    expect(found?.options).toEqual([
      {
        label: "Red",
        detail:
          "A bold, high-energy red that draws strong attention to the button.",
        number: 1,
        checked: null,
        typed: false,
      },
      {
        label: "Green",
        detail:
          "A fresh green that signals success or a positive, go-ahead action.",
        number: 2,
        checked: null,
        typed: false,
      },
      {
        label: "Type something.",
        detail: "",
        number: 3,
        checked: null,
        typed: true,
      },
      {
        label: "Chat about this",
        detail: "",
        number: 4,
        checked: null,
        typed: false,
      },
    ]);
  });

  it("reads a multi-select question with its ticks and the unnumbered Next row", () => {
    const menu = (pointer: number) =>
      [
        "←  ☒ Platforms  ☐ Layout  ✔ Submit  →",
        "",
        "Which platforms should we support?",
        "",
        `${pointer === 0 ? "❯" : " "} 1. [✔] macOS`,
        "         Support Apple desktop systems.",
        `${pointer === 1 ? "❯" : " "} 2. [ ] Linux`,
        "         Support common Linux distributions.",
        `${pointer === 2 ? "❯" : " "} 3. [ ] Type something`,
        `${pointer === 3 ? "❯" : " "}    Next`,
        "─────────────────────────────────────────────",
        "  4. Chat about this",
        "",
        "Enter to select · Tab/Arrow keys to navigate · Esc to cancel",
      ].join("\n");
    const found = plain(screen.choices(menu(1)));
    expect(
      found?.options.map((o) => [o.label, o.number, o.checked, o.typed]),
    ).toEqual([
      ["macOS", 1, true, false],
      ["Linux", 2, false, false],
      ["Type something", 3, false, true],
      ["Next", null, null, false],
      ["Chat about this", 4, null, false],
    ]);
    expect(found?.options[1].detail).toBe(
      "Support common Linux distributions.",
    );
    expect(found?.selected).toBe(1);
    expect(labels(menu(3))?.selected).toBe(3);
    const other = plain(
      screen.choices(menu(1).replace("Type something", "Type something else")),
    );
    expect(other?.options[2].typed).toBe(true);
  });

  it("keeps a preview drawn beside the options out of the labels", () => {
    const text = [
      "Which layout?",
      "",
      "❯ 1. Compact                      ┌──────────────────────────┐",
      "  2. Spacious                     │ +----------------------+ │",
      "                                  │ | Title          [x]   | │",
      "                                  │ | - item one           | │",
      "                                  │ | - item two           | │",
      "                                  │ | [ Save ]  [ Cancel ] | │",
      "                                  │ +----------------------+ │",
      "                                  └──────────────────────────┘",
      "",
      "                                  Notes: press n to add notes",
      "",
      "─────────────────────────────────────────────",
      "  Chat about this",
      "",
      "Enter to select · ↑/↓ to navigate · n to add notes · Tab to switch questions · Esc to",
      "cancel",
    ].join("\n");
    const found = plain(screen.choices(text));
    expect(found?.options.map((o) => [o.label, o.detail])).toEqual([
      ["Compact", ""],
      ["Spacious", ""],
      ["Chat about this", ""],
    ]);
    expect(found?.selected).toBe(0);
  });

  it("finds option 1 above a long list of wrapped descriptions", () => {
    const options = Array.from({ length: 6 }, (_, i) => [
      `${i === 0 ? "❯" : " "} ${i + 1}. Option ${i + 1}`,
      ...Array(5).fill("     a description wrapped over several rows"),
    ]).flat();
    expect(
      labels([...options, "", "Enter to select"].join("\n"))?.options,
    ).toHaveLength(6);
  });

  it("never reads Next or Chat rows as a menu on their own", () => {
    expect(screen.choices("❯ Next\n  Chat about this")).toBeNull();
    expect(screen.choices("Steps:\n1. Build\n2. Test\n❯ Next\n")).toBeNull();
  });

  it("reads a menu without numbers above its key hint, such as Claude's folder trust question", () => {
    const text = [
      "Accessing workspace:",
      "",
      "/Users/me",
      "",
      "Quick safety check: Is this a project you created or one you trust?",
      "",
      "Security guide",
      "",
      "❯ No, exit",
      "  Yes, I trust this folder",
      "",
      "Enter to confirm · Esc to cancel",
    ].join("\n");
    expect(labels(text)).toEqual({
      options: ["No, exit", "Yes, I trust this folder"],
      selected: 0,
    });
    const moved = text
      .replace("❯ No, exit", "  No, exit")
      .replace("  Yes, I trust", "❯ Yes, I trust");
    expect(labels(moved)?.selected).toBe(1);
  });

  it("never reads a prompt or loose lines as a menu without numbers", () => {
    const idle = [
      "⏺ Done.",
      "────────",
      "❯ fix the tests",
      "  and run them",
      "────────",
      "  ? for shortcuts",
    ].join("\n");
    expect(screen.choices(idle)).toBeNull();
    const ragged = ["❯ One", "    Two", "", "Enter to confirm"].join("\n");
    expect(screen.choices(ragged)).toBeNull();
    expect(screen.choices("❯ Only one\n\nEnter to confirm")).toBeNull();
  });

  it("starts over when a newer menu begins below an old one", () => {
    const text = [
      "❯ 1. Old",
      "  2. Older",
      "next:",
      "  1. New",
      "❯ 2. Newer",
    ].join("\n");
    expect(labels(text)).toEqual({
      options: ["New", "Newer"],
      selected: 1,
    });
  });
});

describe("keysFor", () => {
  it("moves with arrows from the selected option, then confirms", () => {
    expect(plain(screen.keysFor(0, 2))).toEqual(["down", "down", "enter"]);
    expect(plain(screen.keysFor(2, 1))).toEqual(["up", "enter"]);
    expect(plain(screen.keysFor(1, 1))).toEqual(["enter"]);
  });

  it("only moves the pointer to the free-text row, so the answer can be typed", () => {
    expect(plain(screen.keysFor(0, 2, false))).toEqual(["down", "down"]);
    expect(plain(screen.keysFor(2, 2, false))).toEqual([]);
  });
});

describe("lineKinds", () => {
  it("tints diff lines only inside a diff, so markdown bullets stay plain", () => {
    const kinds = screen.lineKinds([
      "- a markdown bullet",
      "diff --git a/x b/x",
      "@@ -1,2 +1,2 @@",
      "-old",
      "+new",
      " same",
      "Done editing.",
      "- another bullet",
    ]);
    expect(plain(kinds)).toEqual(["", "dim", "dim", "del", "add", "", "", ""]);
  });

  it("tints numbered agent diffs, errors, warnings, successes and agent steps", () => {
    expect(
      plain(
        screen.lineKinds([
          "     12 +  const fresh = true;",
          "     13 -  const stale = false;",
          "error[E0308]: mismatched types",
          "Found 0 errors.",
          "warning: unused variable",
          "Tests passed",
          "⏺ Read(src/app.ts)",
          "  ⎿  Read 40 lines",
          "$ pnpm test",
          "plain text",
        ]),
      ),
    ).toEqual([
      "add",
      "del",
      "err",
      "",
      "warn",
      "ok",
      "step",
      "dim",
      "prompt",
      "",
    ]);
  });
});

describe("wrapped rows", () => {
  const rows = (lines: string[], cols = 60) =>
    plain(screen.wrapRows(lines, screen.lineKinds(lines), cols));
  const long = "word ".repeat(11).trimEnd();

  it("hangs the lead of steps, details, lists and prompts", () => {
    const leads = rows([
      "⏺ Read(app.css)",
      "  ⎿  Read 696 lines",
      "  - an item",
      "  12. a step",
      "> a prompt",
      "plain text",
      "-rw-r--r--  1 me  staff  12 file",
    ]).map((row) => row.lead);
    expect(leads).toEqual(["⏺ ", "  ⎿  ", "  - ", "  12. ", "> ", "", ""]);
  });

  it("joins a line an agent broke at the terminal width with its continuation", () => {
    const result = rows([
      `⏺ ${long} the`,
      "  rest of it.",
      "  - a new item",
      "    wrapped item",
    ]);
    expect(result.map((row) => row.lead + row.body)).toEqual([
      `⏺ ${long} the rest of it.`,
      "  - a new item",
      "    wrapped item",
    ]);
  });

  it("keeps short lines, diffs and unknown widths apart", () => {
    expect(rows(["⏺ short line", "  next"]).length).toBe(2);
    expect(rows([`⏺ ${long}`, "  next"], 0).length).toBe(2);
    const diff = rows(["@@ -1 +1 @@", `-${long}`, `+${long}`, " context"]);
    expect(diff.map((row) => row.kind)).toEqual(["dim", "del", "add", ""]);
  });

  it("clips rules and drops a box's padding and right edge", () => {
    const result = rows([
      "╭────────────╮",
      "│ ✻ Welcome    │",
      "│              │",
      "──── Title ─────────",
    ]);
    expect(result.map((row) => row.rule)).toEqual([true, false, false, true]);
    expect(result[1]).toMatchObject({
      lead: "│ ✻ ",
      body: "Welcome",
      tail: "    │",
    });
    expect(result[2]).toMatchObject({
      lead: "",
      body: "│",
      tail: "              │",
    });
  });

  it("keeps every line's text when nothing is joined", () => {
    const lines = ["│ a │ b │", "  x  ", "", "> ", "──────────", "\tindented"];
    expect(rows(lines).map((row) => row.lead + row.body + row.tail)).toEqual(
      lines,
    );
  });
});

describe("where wrapped rows come from", () => {
  const read = (lines: string[], spans: ([number, number, number] | " ")[]) =>
    spans
      .map((span) =>
        span === " " ? " " : lines[span[0]].slice(span[1], span[2]),
      )
      .join("");

  it("every part of a row maps back onto its lines", () => {
    const long = "word ".repeat(11).trimEnd();
    const lines = [
      `\u23fa ${long} the  `,
      "  rest of it.",
      "\u2502 box     \u2502",
      "\u2500".repeat(12),
    ];
    const rows = plain(screen.wrapRows(lines, screen.lineKinds(lines), 60));
    expect(rows).toHaveLength(3);
    for (const row of rows) {
      expect(row.src.lead ? read(lines, [row.src.lead]) : "").toBe(row.lead);
      expect(read(lines, row.src.body)).toBe(row.body);
      expect(row.src.tail ? read(lines, [row.src.tail]) : "").toBe(row.tail);
    }
    expect(rows[0].src.body).toEqual([
      [0, 2, long.length + 6],
      " ",
      [1, 2, 13],
    ]);
  });
});

describe("style slices", () => {
  it("cuts runs to a range and keeps the default past them", () => {
    expect(plain(screen.slices("abcdef", [2, 0, 2, 1], 1, 6))).toEqual([
      ["b", 0],
      ["cd", 1],
      ["ef", -1],
    ]);
    expect(plain(screen.slices("abc", null, 0, 3))).toEqual([["abc", -1]]);
    expect(plain(screen.slices("abc", [3, 4], 1, 1))).toEqual([]);
  });
});

describe("question", () => {
  it("reads the lines just above option 1", () => {
    const text = [
      "⏺ Done reading.",
      "",
      " ☐ Branch",
      "",
      "Which branch should I base the fix on?",
      "It decides the release.",
      "",
      "❯ 1. main",
      "  2. release/2.4",
      "  3. Type something.",
      "",
      "Enter to select · ↑/↓ to navigate · Esc to cancel",
    ].join("\n");
    expect(screen.question(text)).toBe(
      "Which branch should I base the fix on? It decides the release.",
    );
  });

  it("stops at a rule and is empty without a menu", () => {
    const text =
      "──────────────────────\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n";
    expect(screen.question(text)).toBe("Do you want to proceed?");
    expect(screen.question("just output\n")).toBe("");
    expect(screen.question("❯ 1. Yes\n  2. No")).toBe("");
  });
});
