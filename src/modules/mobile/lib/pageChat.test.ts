import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";

type Inline = { t: string; v: string; href?: string };
type Block = Record<string, unknown> & { type: string };
type Chat = {
  blocks(text: string): Block[];
  inline(text: string): Inline[];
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
