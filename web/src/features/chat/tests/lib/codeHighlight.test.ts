import { highlight } from "@/core/codeHighlight";
import { describe, expect, it, vi } from "vitest";

const streamCalls = vi.hoisted(() => {
  const calls: Array<{ start: number; from: number }> = [];
  const parser = {
    startState: () => ({}),
    token(stream: {
      start: number;
      pos: number;
      eatWhile: (match: RegExp) => boolean;
      next: () => string | void;
    }) {
      const from = stream.pos;
      if (!stream.eatWhile(/\w/)) stream.next();
      calls.push({ start: stream.start, from });
      return "keyword";
    },
  };
  return { calls, parser };
});

vi.mock("@codemirror/legacy-modes/mode/clike", () => ({
  c: streamCalls.parser,
}));

describe("chat code highlighting", () => {
  it.each(["js", "javascript", "ts", "typescript", "jsx", "tsx"])(
    "highlights %s keywords, strings and comments and preserves source text",
    async (language) => {
      const code = 'const answer = "hello";\n// comment';
      const nodes = await highlight(code, language);
      expect(nodes).not.toBeNull();
      if (!nodes) throw new Error(`Missing language for ${language}`);

      const tokens = nodes.filter((node) => node.kind === "text");
      const classesFor = (value: string) =>
        tokens.find((node) => node.value === value)?.cls.split(" ");
      expect(classesFor("const")).toContain("tok-keyword");
      expect(classesFor('"hello"')).toContain("tok-string");
      expect(classesFor("// comment")).toContain("tok-comment");
      expect(
        nodes
          .map((node) => (node.kind === "break" ? "\n" : node.value))
          .join(""),
      ).toBe(code);
    },
  );
});

describe("stream code highlighting", () => {
  it("starts every token at the stream position", async () => {
    streamCalls.calls.length = 0;
    await highlight("abc def", "c");
    expect(streamCalls.calls.length).toBeGreaterThan(1);
    expect(streamCalls.calls.map((call) => call.start)).toEqual(
      streamCalls.calls.map((call) => call.from),
    );
  });
});
