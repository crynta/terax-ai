import { StringStream } from "@codemirror/language";
import { describe, expect, it } from "vitest";
import { zig } from "@/core/editor/zigMode";

function tokens(line: string, state = zig.startState?.(2)) {
  if (!state) throw new Error("no start state");
  const out: [string, string | null][] = [];
  const stream = new StringStream(line, 4, 2);
  while (!stream.eol()) {
    stream.start = stream.pos;
    const style = zig.token(stream, state);
    const text = stream.current();
    if (text.trim()) out.push([text, style]);
  }
  return out;
}

describe("zig stream mode", () => {
  it("highlights declarations, builtins, and strings", () => {
    expect(tokens('const std = @import("std");')).toEqual([
      ["const", "keyword"],
      ["std", "variable"],
      ["=", "operator"],
      ["@import", "builtin"],
      ["(", null],
      ['"std"', "string"],
      [")", null],
      [";", null],
    ]);
  });

  it("marks the name after fn as a definition, then resets", () => {
    expect(tokens("pub fn build(b: *std.Build) void {")).toEqual([
      ["pub", "keyword"],
      ["fn", "keyword"],
      ["build", "def"],
      ["(", null],
      ["b", "variable"],
      [":", null],
      ["*", "operator"],
      ["std", "variable"],
      [".", null],
      ["Build", "type"],
      [")", null],
      ["void", "type"],
      ["{", null],
    ]);
  });

  it("treats field and enum literals as properties but not ranges", () => {
    expect(tokens(".backend = .sdl3, 0..len")).toEqual([
      [".", null],
      ["backend", "property"],
      ["=", "operator"],
      [".", null],
      ["sdl3", "property"],
      [",", null],
      ["0", "number"],
      [".", null],
      [".", null],
      ["len", "variable"],
    ]);
  });

  it("reads comments, multiline strings, numbers, and int types", () => {
    expect(tokens("/// doc")).toEqual([["/// doc", "comment"]]);
    expect(tokens('\\\\ raw "text" // not a comment')).toEqual([
      ['\\\\ raw "text" // not a comment', "string-2"],
    ]);
    expect(tokens("0x1F_FF 1_000.5e-3 0b1010 u7 'a' '\\''")).toEqual([
      ["0x1F_FF", "number"],
      ["1_000.5e-3", "number"],
      ["0b1010", "number"],
      ["u7", "type"],
      ["'a'", "string"],
      ["'\\''", "string"],
    ]);
  });

  it("indents by bracket depth across lines", () => {
    const state = zig.startState?.(4);
    if (!state) throw new Error("no start state");
    tokens("fn main() void {", state);
    tokens("    const x = .{", state);
    const cx = { unit: 4 } as Parameters<NonNullable<typeof zig.indent>>[2];
    expect(zig.indent?.(state, "", cx)).toBe(8);
    expect(zig.indent?.(state, "}", cx)).toBe(4);
  });
});
