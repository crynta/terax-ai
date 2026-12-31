import type { StreamParser, StringStream } from "@codemirror/language";

interface ZigState {
  depth: number;
  afterFn: boolean;
}

const set = (words: string) => new Set(words.split(" "));

const KEYWORDS = set(
  "addrspace align allowzero and anyframe anytype asm async await break callconv catch comptime const continue defer else enum errdefer error export extern fn for if inline linksection noalias noinline nosuspend opaque or orelse packed pub resume return struct suspend switch test threadlocal try union unreachable usingnamespace var volatile while",
);

const TYPES = set(
  "anyerror anyopaque bool c_char c_int c_long c_longdouble c_longlong c_short c_uint c_ulong c_ulonglong c_ushort comptime_float comptime_int f16 f32 f64 f80 f128 isize noreturn type usize void",
);

const ATOMS = set("true false null undefined");

const NUMBER =
  /^(?:0x[\da-fA-F_]+(?:\.[\da-fA-F_]+)?(?:[pP][-+]?[\d_]+)?|0o[0-7_]+|0b[01_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][-+]?[\d_]+)?)/;

function eatQuoted(stream: StringStream, quote: string) {
  let escaped = false;
  for (let ch = stream.next(); ch != null; ch = stream.next()) {
    if (ch === quote && !escaped) return;
    escaped = !escaped && ch === "\\";
  }
}

function identifier(
  stream: StringStream,
  state: ZigState,
  afterFn: boolean,
): string {
  const word = stream.current();
  if (KEYWORDS.has(word)) {
    state.afterFn = word === "fn";
    return "keyword";
  }
  if (afterFn) return "def";
  if (ATOMS.has(word)) return "atom";
  if (TYPES.has(word) || /^[iu]\d+$/.test(word)) return "type";
  // Zig convention: PascalCase names are types.
  if (/^[A-Z]/.test(word)) return "type";
  const before = stream.string.slice(0, stream.start);
  if (before.endsWith(".") && !before.endsWith("..")) return "property";
  return "variable";
}

export const zig: StreamParser<ZigState> = {
  name: "zig",
  startState: () => ({ depth: 0, afterFn: false }),
  copyState: (s) => ({ ...s }),
  token(stream, state) {
    if (stream.eatSpace()) return null;
    const wasAfterFn = state.afterFn;
    state.afterFn = false;

    if (stream.match("//")) {
      stream.skipToEnd();
      return "comment";
    }
    // Multiline string literal: every line starts with `\\` and runs to EOL.
    if (stream.match("\\\\")) {
      stream.skipToEnd();
      return "string-2";
    }
    const ch = stream.peek() ?? "";
    if (ch === '"' || ch === "'") {
      stream.next();
      eatQuoted(stream, ch);
      return "string";
    }
    if (ch === "@") {
      stream.next();
      if (stream.peek() === '"') {
        stream.next();
        eatQuoted(stream, '"');
        return "variable";
      }
      stream.eatWhile(/\w/);
      return "builtin";
    }
    if (stream.match(NUMBER)) return "number";
    if (stream.match(/^[A-Za-z_]\w*/))
      return identifier(stream, state, wasAfterFn);
    stream.next();
    if ("{([".includes(ch)) state.depth++;
    else if ("})]".includes(ch)) state.depth = Math.max(0, state.depth - 1);
    else if ("+-*/%=<>!&|^~?".includes(ch)) {
      stream.eatWhile(/[-+*/%=<>!&|^~?]/);
      return "operator";
    }
    return null;
  },
  indent(state, textAfter, cx) {
    const closing = /^[}\])]/.test(textAfter) ? 1 : 0;
    return Math.max(0, state.depth - closing) * cx.unit;
  },
  languageData: {
    commentTokens: { line: "//" },
    indentOnInput: /^\s*[}\])]$/,
  },
};
