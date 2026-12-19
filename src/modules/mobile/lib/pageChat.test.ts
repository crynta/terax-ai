import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";

type Inline = { t: string; v: string; href?: string };
type Block = Record<string, unknown> & { type: string };
type Item = Record<string, unknown>;
type ToolView = {
  name: string;
  server: string;
  arg: string;
  preview: string[];
  more: number;
  lines: number;
  wrap: boolean;
};
type Chat = {
  blocks(text: string): Block[];
  inline(text: string): Inline[];
  chatType(
    font: string,
    size: string,
  ): { mono: boolean; size: number; code: number; line: number };
  turnTime(at: unknown, now: Date): string;
  toolView(item: Item): ToolView;
  itemKey(item: unknown): string;
  reuse(before: string[], after: string[]): { drop: number; keep: number };
  long(text: unknown, lines: number, chars: number): boolean;
};

// The phone page's own file, run as the browser runs it.
function load(): Chat {
  const source = readFileSync(
    new URL(
      "../../../../src-tauri/src/modules/mobile/page/chat.js",
      import.meta.url,
    ),
    "utf8",
  );
  const sandbox: { TeraxChat?: Chat } = {};
  runInNewContext(source, sandbox);
  if (!sandbox.TeraxChat) throw new Error("chat.js did not load");
  return sandbox.TeraxChat;
}

const chat = load();
const plain = <T>(value: T): T => JSON.parse(JSON.stringify(value));

describe("chat inline", () => {
  it("reads code, bold, italic and http links; everything else is text", () => {
    expect(
      plain(
        chat.inline(
          "run `npm test`, **now** or *later*: [docs](https://x.dev/a)",
        ),
      ),
    ).toEqual([
      { t: "text", v: "run " },
      { t: "code", v: "npm test" },
      { t: "text", v: ", " },
      { t: "bold", v: "now" },
      { t: "text", v: " or " },
      { t: "italic", v: "later" },
      { t: "text", v: ": " },
      { t: "link", v: "docs", href: "https://x.dev/a" },
    ]);
  });

  it("leaves snake_case, lone stars and other link schemes as text", () => {
    expect(plain(chat.inline("a_b_c and 2 * 3 * 4"))).toEqual([
      { t: "text", v: "a_b_c and 2 * 3 * 4" },
    ]);
    expect(plain(chat.inline("[x](javascript:alert(1))"))).toEqual([
      { t: "text", v: "[x](javascript:alert(1))" },
    ]);
  });
});

describe("chat blocks", () => {
  it("reads headings, lists, quotes, rules, tables and paragraphs", () => {
    const blocks = plain(
      chat.blocks(
        [
          "## Plan",
          "First line",
          "same paragraph",
          "",
          "- one",
          "  continued",
          "- two",
          "",
          "3. three",
          "4. four",
          "",
          "> quoted",
          "---",
          "| a | b |",
          "| 1 | 2 |",
        ].join("\n"),
      ),
    );
    expect(blocks.map((block) => block.type)).toEqual([
      "heading",
      "para",
      "list",
      "list",
      "quote",
      "rule",
      "table",
    ]);
    expect(blocks[1].inline).toEqual([
      { t: "text", v: "First line same paragraph" },
    ]);
    expect(blocks[2]).toMatchObject({ ordered: false });
    expect((blocks[2].items as { inline: Inline[] }[])[0].inline).toEqual([
      { t: "text", v: "one" },
      { t: "text", v: " " },
      { t: "text", v: "continued" },
    ]);
    expect(blocks[3]).toMatchObject({ ordered: true, start: 3 });
    expect(blocks[6].text).toBe("| a | b |\n| 1 | 2 |");
  });

  it("keeps fenced code as is, including what looks like Markdown", () => {
    const blocks = plain(
      chat.blocks("```ts\n# not a heading\n- not a list\n```\nafter"),
    );
    expect(blocks[0]).toEqual({
      type: "code",
      lang: "ts",
      text: "# not a heading\n- not a list",
    });
    expect(blocks[1].type).toBe("para");
  });

  it("an unclosed fence runs to the end", () => {
    expect(plain(chat.blocks("```\ncode\nmore"))).toEqual([
      { type: "code", lang: "", text: "code\nmore" },
    ]);
  });
});

describe("chat type", () => {
  it("keeps monospace a step smaller than the reading fonts, code a step below the text", () => {
    expect(plain(chat.chatType("terminal", "m"))).toEqual({
      mono: true,
      size: 13,
      code: 12,
      line: 1.55,
    });
    expect(chat.chatType("jetbrains", "l").size).toBe(14.5);
    expect(plain(chat.chatType("system", "s"))).toEqual({
      mono: false,
      size: 14,
      code: 12,
      line: 1.55,
    });
    expect(chat.chatType("serif", "m").line).toBe(1.62);
    expect(chat.chatType("rounded", "huge").size).toBe(15.5);
    for (const font of [
      "terminal",
      "jetbrains",
      "system",
      "rounded",
      "serif",
    ]) {
      const type = chat.chatType(font, "m");
      expect(type.code).toBeLessThan(type.size);
    }
  });
});

describe("turn time", () => {
  const now = new Date(2026, 11, 18, 16, 5);
  it("shows the clock today and the day before it otherwise", () => {
    expect(chat.turnTime(new Date(2026, 11, 18, 9, 7).toISOString(), now)).toBe(
      "09:07",
    );
    expect(
      chat.turnTime(new Date(2026, 11, 17, 22, 41).toISOString(), now),
    ).toBe("Dec 17, 22:41");
    expect(chat.turnTime(new Date(2025, 0, 3, 8, 0).toISOString(), now)).toBe(
      "Jan 3 2025, 08:00",
    );
  });

  it("shows nothing for a missing or unreadable time", () => {
    expect(chat.turnTime(undefined, now)).toBe("");
    expect(chat.turnTime("", now)).toBe("");
    expect(chat.turnTime("not a time", now)).toBe("");
    expect(chat.turnTime(12, now)).toBe("");
  });
});

describe("tool view", () => {
  const lines = (count: number) =>
    Array.from({ length: count }, (_, i) => `line ${i + 1}`).join("\n");

  it("shows a command's first three lines and counts the rest", () => {
    const view = chat.toolView({
      role: "tool",
      name: "Bash",
      summary: "pnpm test",
      result: lines(16),
      error: false,
    });
    expect(plain(view)).toEqual({
      name: "Bash",
      server: "",
      arg: "pnpm test",
      preview: ["line 1", "line 2", "line 3"],
      more: 13,
      lines: 16,
      wrap: false,
    });
  });

  it("never folds a single line, and skips blank lines in the preview", () => {
    expect(
      plain(chat.toolView({ name: "Bash", result: lines(4) })).preview,
    ).toHaveLength(4);
    const view = chat.toolView({
      name: "Bash",
      result: " RUN v3\n\n ok a\n ok b\n\n",
    });
    expect(plain(view.preview)).toEqual([" RUN v3", " ok a", " ok b"]);
    expect(view.more).toBe(0);
  });

  it("folds a file read entirely, shows one line of an edit and four of an error", () => {
    const read = chat.toolView({
      name: "Read",
      summary: "/a.ts",
      result: lines(20),
    });
    expect([read.preview.length, read.more, read.lines]).toEqual([0, 20, 20]);
    const edit = chat.toolView({ name: "Edit", result: lines(3) });
    expect([edit.preview.length, edit.more]).toEqual([1, 2]);
    const failed = chat.toolView({
      name: "Edit",
      result: lines(9),
      error: true,
    });
    expect([failed.preview.length, failed.more, failed.wrap]).toEqual([
      4,
      5,
      true,
    ]);
  });

  it("names MCP tools by their own name, hides TodoWrite's echo and wraps prose", () => {
    const mcp = chat.toolView({
      name: "mcp__claude-in-chrome__navigate",
      summary: "{}",
      result: "ok",
    });
    expect([mcp.name, mcp.server]).toEqual(["navigate", "claude-in-chrome"]);
    const todo = chat.toolView({
      name: "TodoWrite",
      summary: '{"todos":[]}',
      result: "Todos have been modified successfully.",
    });
    expect([todo.arg, todo.lines]).toEqual(["", 0]);
    expect(chat.toolView({ name: "Task", result: "done" }).wrap).toBe(true);
    const running = chat.toolView({ name: "Bash", summary: "sleep 9" });
    expect([running.lines, running.more]).toEqual([0, 0]);
  });
});

describe("item reuse", () => {
  it("keys change with any shown field", () => {
    const tool = { role: "tool", name: "Bash", summary: "ls", error: false };
    expect(chat.itemKey(tool)).not.toBe(chat.itemKey({ ...tool, result: "a" }));
    expect(chat.itemKey({ ...tool, result: "a" })).not.toBe(
      chat.itemKey({ ...tool, result: "a", error: true }),
    );
    expect(chat.itemKey(null)).toBe("");
  });

  it("keeps the unchanged run, dropping what left the front", () => {
    expect(plain(chat.reuse([], ["a", "b"]))).toEqual({ drop: 0, keep: 0 });
    expect(plain(chat.reuse(["a", "b"], ["a", "b", "c"]))).toEqual({
      drop: 0,
      keep: 2,
    });
    expect(plain(chat.reuse(["a", "b", "c"], ["a", "b", "x"]))).toEqual({
      drop: 0,
      keep: 2,
    });
    expect(plain(chat.reuse(["a", "b", "c"], ["b", "c", "d"]))).toEqual({
      drop: 1,
      keep: 2,
    });
    expect(plain(chat.reuse(["a", "b"], ["x", "y"]))).toEqual({
      drop: 2,
      keep: 0,
    });
    expect(plain(chat.reuse(["a", "b"], []))).toEqual({ drop: 0, keep: 0 });
  });
});

describe("long", () => {
  it("counts lines and characters", () => {
    expect(chat.long("a\nb\nc", 3, 100)).toBe(false);
    expect(chat.long("a\nb\nc\nd", 3, 100)).toBe(true);
    expect(chat.long("abcdef", 3, 5)).toBe(true);
    expect(chat.long(undefined, 3, 5)).toBe(false);
  });
});
