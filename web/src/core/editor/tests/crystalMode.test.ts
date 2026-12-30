import { StringStream } from "@codemirror/language";
import { describe, expect, it } from "vitest";
import { crystal } from "@/core/editor/crystalMode";

function read(code: string) {
  const state = crystal.startState?.(2);
  if (!state) throw new Error("no start state");
  const out: [string, string | null][] = [];
  for (const line of code.split("\n")) {
    const stream = new StringStream(line, 2, 2);
    while (!stream.eol()) {
      stream.start = stream.pos;
      const style = crystal.token(stream, state);
      const text = stream.current();
      if (text.trim()) out.push([text, style]);
    }
  }
  return { state, out, styles: Object.fromEntries(out) };
}

function indent(code: string, textAfter = "") {
  const cx = { unit: 2 } as Parameters<NonNullable<typeof crystal.indent>>[2];
  return crystal.indent?.(read(code).state, textAfter, cx);
}

describe("crystal stream mode", () => {
  it("highlights definitions, types, and instance variables", () => {
    expect(read("def self.call(@id : Int64) : Nil").out).toEqual([
      ["def", "keyword"],
      ["self", "atom"],
      [".", "operator"],
      ["call", "def"],
      ["(", null],
      ["@id", "property"],
      [":", "operator"],
      ["Int64", "type"],
      [")", null],
      [":", "operator"],
      ["Nil", "type"],
    ]);
  });

  it("reads numbers with suffixes and escaped characters", () => {
    expect(read("10_i64 0xFF_u8 1.5e-3_f32 '\\n' '\\''").out).toEqual([
      ["10_i64", "number"],
      ["0xFF_u8", "number"],
      ["1.5e-3_f32", "number"],
      ["'\\n'", "string"],
      ["'\\''", "string"],
    ]);
  });

  it("tells regexes and percent literals from operators", () => {
    expect(read("a / b / c").styles["/"]).toBe("operator");
    expect(read("a % b").styles["%"]).toBe("operator");
    expect(read('x =~ /"/i').styles['"/i']).toBe("string-2");
    expect(read("a = %w(b (c) d)").out.at(-1)).toEqual(["b (c) d)", "string"]);
  });

  it("starts heredocs on the next line and resumes after them", () => {
    const { styles, state } = read(
      "run(<<-SQL, id)\n  SELECT #{name}\n  SQL\nputs 1",
    );
    expect(styles.id).toBe("variable");
    expect(styles["  SELECT "]).toBe("string");
    expect(styles.name).toBe("variable");
    expect(styles.puts).toBe("variable");
    expect(state.frames).toEqual([]);
  });

  it("interpolates in %W but not in %w", () => {
    const upper = read("a = %W(b#{c} d)\nputs 1");
    expect(upper.styles.c).toBe("variable");
    expect(upper.styles.puts).toBe("variable");
    expect(upper.state.frames).toEqual([]);
    expect(read("a = %w(b#{c} d)").out.at(-1)).toEqual(["b#{c} d)", "string"]);
  });

  it("escapes delimiters in %w and %i but not in %q", () => {
    for (const code of ["%w(a\\(b c)", "%w(a\\) b)", "%i(a\\(b c)", "%q(a\\)"])
      expect(read(code).state.frames).toEqual([]);
    expect(read("%w(a\\#{b})").out.at(-1)).toEqual(["a\\#{b})", "string"]);
  });

  it("ends heredocs only on a line that holds nothing but the name", () => {
    for (const line of ["TEXT: example", "TEXT.", "TEXT ", "TEXTS"]) {
      const { state, styles } = read(
        `a = <<-TEXT\n  ${line}\n  b\n  TEXT\nputs 1`,
      );
      expect(styles["  b"]).toBe("string");
      expect(styles.puts).toBe("variable");
      expect(state.frames).toEqual([]);
    }
  });

  it("ends heredocs in CRLF text", () => {
    const { state, styles } = read(
      "a = <<-TEXT\r\nTEXT \r\nb\r\n  TEXT\r\nputs 1",
    );
    expect(styles["b\r"]).toBe("string");
    expect(styles.puts).toBe("variable");
    expect(state.frames).toEqual([]);
  });

  it("allows keywords as names", () => {
    expect(read("getter end : Time").styles.end).toBe("variable");
    expect(read("range.end").styles.end).toBe("property");
    expect(read("new(if: 1)").styles["if:"]).toBe("atom");
  });

  it("opens blocks for expressions but not for suffixes", () => {
    expect(indent("return 1 if x")).toBe(0);
    expect(indent("list[0]? if x")).toBe(0);
    expect(indent("abstract def name")).toBe(0);
    expect(indent("if x")).toBe(2);
    expect(indent("list.each do |x|\n  x.each do |y|")).toBe(4);
    expect(indent("if x", "end")).toBe(0);
    expect(indent("a = case b", "end")).toBe(4);
  });

  it("keeps blocks balanced across macro branches", () => {
    const code =
      "{% if flag?(:x) %}\n  class A\n{% else %}\n  struct A\n{% end %}\nend";
    expect(read(code).state.frames).toEqual([]);
    expect(read('"{{name}}"').out).toHaveLength(2);
  });
});
