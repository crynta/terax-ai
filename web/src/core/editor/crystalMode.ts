import type { StreamParser, StringStream } from "@codemirror/language";

type Frame =
  // Opened by a keyword, closed by `end`. `macro` marks code that may contain
  // macro tags inside its strings.
  | { kind: "block"; word: string; indent: number; macro: boolean }
  | { kind: "bracket"; close: string; indent: number; style: string | null }
  | { kind: "interpolation"; indent: number }
  | { kind: "tag"; close: string; indent: number }
  | {
      kind: "quote";
      open: string;
      close: string;
      depth: number;
      style: string;
      escapes: boolean;
      interpolates: boolean;
    }
  | {
      kind: "heredoc";
      word: string;
      escapes: boolean;
      interpolates: boolean;
    };

type Text = Extract<Frame, { kind: "quote" | "heredoc" }>;

interface CrystalState {
  frames: Frame[];
  // Heredocs start on the line after the one that names them.
  heredocs: Text[];
  // What came before decides whether `/` divides and whether `if` is a suffix.
  before: "start" | "name" | "value";
  naming: boolean;
  // Where the statement began: its `do` may come several lines later.
  indent: number;
  continues: boolean;
}

const set = (words: string) => new Set(words.split(" "));

const KEYWORDS = set(
  "abstract alias alignof as as? asm begin break case def do else elsif end ensure extend forall fun if in include instance_alignof instance_sizeof is_a? next nil? of offsetof pointerof previous_def private protected require rescue responds_to? return select sizeof super then typeof uninitialized unless until when while with yield __DIR__ __END_LINE__ __FILE__ __LINE__",
);
// Also usable as names, so these count only in front of what they declare.
const DECLARATIONS = set("annotation class enum lib module struct");
const ATOMS = set("true false nil self");
const PSEUDO_METHODS = set("as as? is_a? nil? responds_to?");
const CONDITIONS = set("if unless while until");
const BLOCKS = set("begin case def do fun");
const ENDS_VALUE = set(
  "break end next nil? previous_def return super yield __DIR__ __END_LINE__ __FILE__ __LINE__",
);
const BUILTINS = set(
  "class_getter class_getter? class_getter! class_property class_property? class_property! class_setter def_clone def_equals def_equals_and_hash def_hash delegate forward_missing_to getter getter? getter! property property? property! raise record setter",
);

const IDENT = /^[a-z_\u00a0-\uffff][\w\u00a0-\uffff]*(?:[?!](?!=))?/;
const TYPE = /^[A-Z][\w\u00a0-\uffff]*/;
const NUMBER =
  /^(?:0x[\da-fA-F_]+|0o[0-7_]+|0b[01_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][-+]?\d[\d_]*)?)(?:[iu](?:8|16|32|64|128)|f(?:32|64))?/;
const CHAR =
  /^'(?:[^'\\]|\\(?:u\{[\da-fA-F ]+\}|u[\da-fA-F]{4}|x[\da-fA-F]{2}|[0-7]{1,3}|.))'/u;
const METHOD_OPERATOR =
  /^(?:\[\][?=]?|<=>|===?|=~|![=~]?|&?\*\*|&[-+*]|<<|>>|<=|>=|\/\/|[-+*/%<>&|^~])/;
const SYMBOL =
  /^:(?:[A-Za-z_\u00a0-\uffff][\w\u00a0-\uffff]*(?:[?!]|=(?![=>~]))?|\[\][?=]?|<=>|===?|=~|![=~]?|\*\*|<<|>>|<=|>=|\/\/|[-+*/%<>&|^~](?=[\s,)\]}]|$))/;
const OPERATOR = /^(?:->|=>|\.{1,3}|::|&\.|[-+*/%<>=!&|^~]+|[?:])/;
const HEREDOC = /^<<-(?:'([^'\n]+)'|([A-Za-z_]\w*))/;
const PERCENT = /^%([wWiqQrx]?)([([{<|])/;
const PAIRS: Record<string, string> = {
  "(": ")",
  "[": "]",
  "{": "}",
  "<": ">",
};

const isText = (frame: Frame | undefined): frame is Text =>
  frame?.kind === "quote" || frame?.kind === "heredoc";

const inTag = (state: CrystalState) =>
  state.frames.some((frame) => frame.kind === "tag");

// Text and interpolations shield the code around them from a stray closer.
function findFrame(state: CrystalState, wanted: (frame: Frame) => boolean) {
  for (let i = state.frames.length - 1; i >= 0; i--) {
    const frame = state.frames[i];
    if (wanted(frame)) return i;
    if (isText(frame) || frame.kind === "interpolation") return -1;
  }
  return -1;
}

const isTagBlock = (frame: Frame) =>
  frame.kind === "block" && frame.word === "{%";

function closeBlock(state: CrystalState) {
  if (inTag(state)) {
    // Branches of a macro condition may open a block that outlives it.
    const i = findFrame(state, isTagBlock);
    if (i >= 0) state.frames.splice(i, 1);
    return;
  }
  const i = findFrame(
    state,
    (frame) => frame.kind === "block" && !isTagBlock(frame),
  );
  if (i >= 0)
    state.frames = state.frames.filter((f, at) => at < i || isTagBlock(f));
}

function nextBranch(state: CrystalState) {
  if (!inTag(state)) return;
  const i = findFrame(state, isTagBlock);
  if (i >= 0)
    state.frames = state.frames.filter((f, at) => at <= i || f.kind === "tag");
}

function openQuote(
  state: CrystalState,
  open: string,
  style = "string",
  escapes = true,
  interpolates = escapes,
) {
  const close = PAIRS[open] ?? open;
  state.frames.push({
    kind: "quote",
    open,
    close,
    depth: 0,
    style,
    escapes,
    interpolates,
  });
  return style;
}

function openTag(stream: StringStream, state: CrystalState): string | null {
  const tag = stream.match(/^\{[{%]/) as RegExpMatchArray | null;
  if (!tag) return null;
  const close = tag[0] === "{{" ? "}}" : "%}";
  state.frames.push({ kind: "tag", close, indent: stream.indentation() });
  state.before = "start";
  return "meta";
}

function readText(
  stream: StringStream,
  state: CrystalState,
  frame: Text,
): string | null {
  const style = frame.kind === "quote" ? frame.style : "string";
  if (frame.kind === "heredoc" && stream.sol()) {
    if (stream.string.trimStart().replace(/\r$/, "") === frame.word) {
      stream.eatSpace();
      stream.match(frame.word);
      state.frames.pop();
      state.before = "value";
      return style;
    }
  }
  const tags = state.frames.some((f) => f.kind === "block" && f.macro);
  const start = stream.pos;
  while (!stream.eol()) {
    if (frame.interpolates && stream.match("#{", false)) {
      if (stream.pos > start) return style;
      stream.match("#{");
      state.frames.push({
        kind: "interpolation",
        indent: stream.indentation(),
      });
      state.before = "start";
      return "meta";
    }
    if (tags && stream.match(/^\{[{%]/, false))
      return stream.pos > start ? style : openTag(stream, state);
    const ch = stream.next();
    if (ch === "\\" && frame.escapes) {
      stream.next();
    } else if (frame.kind === "quote") {
      if (ch === frame.close) {
        if (frame.depth === 0) {
          if (style === "string-2") stream.match(/^[imsx]+/);
          state.frames.pop();
          state.before = "value";
          return style;
        }
        frame = { ...frame, depth: frame.depth - 1 };
        state.frames[state.frames.length - 1] = frame;
      } else if (ch === frame.open) {
        frame = { ...frame, depth: frame.depth + 1 };
        state.frames[state.frames.length - 1] = frame;
      }
    }
  }
  return style;
}

function opensBlock(
  word: string,
  stream: StringStream,
  state: CrystalState,
  before: CrystalState["before"],
): boolean {
  if (inTag(state))
    return (
      before === "start" &&
      (CONDITIONS.has(word) ||
        word === "for" ||
        word === "begin" ||
        word === "verbatim")
    );
  if (CONDITIONS.has(word)) return before === "start";
  if (word === "select")
    return before === "start" && stream.match(/^\s*(?:#.*)?$/, false) !== null;
  if (word === "def")
    return !/\babstract\s+$/.test(stream.string.slice(0, stream.start));
  if (word === "fun") return !inLib(state);
  return BLOCKS.has(word);
}

function inLib(state: CrystalState) {
  for (let i = state.frames.length - 1; i >= 0; i--) {
    const frame = state.frames[i];
    if (frame.kind === "block" && !isTagBlock(frame))
      return frame.word === "lib";
  }
  return false;
}

function openBlock(word: string, stream: StringStream, state: CrystalState) {
  const tag = inTag(state);
  const block: Frame = {
    kind: "block",
    word: tag ? "{%" : word,
    // `x = case y` lines its branches up with the keyword.
    indent:
      word === "case" || CONDITIONS.has(word) ? stream.column() : state.indent,
    macro: tag || word === "macro",
  };
  // A macro block belongs to the code around its tag, not to the tag.
  const at = tag
    ? findFrame(state, (frame) => frame.kind === "tag")
    : state.frames.length;
  state.frames.splice(at, 0, block);
}

function readWord(
  stream: StringStream,
  state: CrystalState,
  before: CrystalState["before"],
): string {
  const word = stream.current();
  const member = /(?:^|[^.])\.$/.test(stream.string.slice(0, stream.start));
  state.before = "name";
  if (member) return PSEUDO_METHODS.has(word) ? "keyword" : "property";
  if (stream.match(/^:(?!:)/)) {
    state.before = "start";
    return "atom";
  }
  if (ATOMS.has(word)) {
    state.before = "value";
    return "atom";
  }
  // `getter end : Time` names a method after a keyword.
  if (
    (word === "end" || !ENDS_VALUE.has(word)) &&
    stream.match(/^\s+:\s/, false)
  )
    return "variable";
  const declares =
    (DECLARATIONS.has(word) && stream.match(/^\s+(?:::)?[A-Z{]/, false)) ||
    (word === "macro" && stream.match(/^\s+\S/, false) && before === "start") ||
    (word === "union" && inLib(state) && stream.match(/^\s+[A-Z]/, false));
  if (declares) {
    openBlock(word, stream, state);
    state.naming = word === "macro";
    state.before = "start";
    return "keyword";
  }
  const keyword =
    KEYWORDS.has(word) ||
    (word === "type" && inLib(state)) ||
    (word === "out" &&
      before === "start" &&
      stream.match(/^\s+[a-z_@]/, false)) ||
    ((word === "for" || word === "verbatim") && inTag(state));
  if (keyword) {
    if (word === "end") closeBlock(state);
    else if (word === "else" || word === "elsif") nextBranch(state);
    else if (opensBlock(word, stream, state, before))
      openBlock(word, stream, state);
    state.naming = word === "def" || word === "fun";
    state.before = ENDS_VALUE.has(word) ? "value" : "start";
    return "keyword";
  }
  if (
    BUILTINS.has(word) &&
    before === "start" &&
    stream.match(/^(?:\s+[\w:@"]|\()/, false)
  )
    return "builtin";
  return "variable";
}

function readName(stream: StringStream, state: CrystalState): string | null {
  // `def self.name` and `def Type.name` name what follows the dot.
  if (stream.match(/^self(?=\.)/)) return "atom";
  if (stream.match(/^[A-Z]\w*(?=\.|::)/)) return "type";
  if (stream.match(/^(?:\.|::)/)) return "operator";
  if (stream.match(/^\{\{/, false)) {
    state.naming = false;
    return openTag(stream, state);
  }
  state.naming = false;
  if (
    stream.match(
      /^[A-Za-z_\u00a0-\uffff][\w\u00a0-\uffff]*(?:[?!]|=(?=\())?/,
    ) ||
    stream.match(/^`/) ||
    stream.match(METHOD_OPERATOR)
  ) {
    state.before = "value";
    return "def";
  }
  stream.next();
  return null;
}

function readCode(stream: StringStream, state: CrystalState): string | null {
  if (stream.eatSpace()) return null;
  if (state.naming) return readName(stream, state);

  const before = state.before;
  const top = state.frames.at(-1);
  if (stream.peek() === "#") {
    stream.skipToEnd();
    return "comment";
  }
  if (top?.kind === "interpolation" && stream.eat("}")) {
    state.frames.pop();
    return "meta";
  }
  if (top?.kind !== "bracket" || top.close !== "}") {
    const i = findFrame(state, (frame) => frame.kind === "tag");
    const tag = state.frames[i];
    if (tag?.kind === "tag" && stream.match(tag.close)) {
      state.frames.length = i;
      state.before = tag.close === "}}" ? "value" : "start";
      return "meta";
    }
  }
  const opened = openTag(stream, state);
  if (opened) return opened;

  // `puts /x/` and `puts %w(x)` pass a literal, `a / b` and `a % b` do not.
  const literal =
    before === "start" ||
    (before === "name" && /\s$/.test(stream.string.slice(0, stream.start)));

  state.before = "value";
  if (stream.match(CHAR)) return "string";
  if (stream.match(NUMBER)) return "number";
  if (stream.match(IDENT)) return readWord(stream, state, before);
  if (stream.match(TYPE)) {
    if (stream.match(/^:(?=\s)/)) {
      state.before = "start";
      return "atom";
    }
    return "type";
  }

  const ch = stream.peek() ?? "";
  if (ch === '"' || ch === "`") {
    stream.next();
    return openQuote(state, ch);
  }
  if (ch === "@") {
    if (stream.match("@[")) {
      state.frames.push({
        kind: "bracket",
        close: "]",
        indent: stream.indentation(),
        style: "meta",
      });
      state.before = "start";
      return "meta";
    }
    stream.match(/^@@?[\w\u00a0-\uffff]*/);
    return "property";
  }
  if (stream.match(/^\$(?:[~?]|\d+\??|[A-Za-z_]\w*)/)) return "variable-2";
  if (stream.match(':"')) return openQuote(state, '"', "atom");
  if (stream.match(SYMBOL)) return "atom";

  const heredoc = stream.match(HEREDOC) as RegExpMatchArray | null;
  if (heredoc) {
    const raw = heredoc[1] !== undefined;
    state.heredocs.push({
      kind: "heredoc",
      word: heredoc[1] ?? heredoc[2],
      escapes: !raw,
      interpolates: !raw,
    });
    return "string";
  }
  if (literal && ch === "%") {
    const percent = stream.match(PERCENT) as RegExpMatchArray | null;
    if (percent) {
      const [, type, open] = percent;
      return openQuote(
        state,
        open,
        type === "r" ? "string-2" : "string",
        type !== "q",
        !/[wiq]/.test(type),
      );
    }
    if (before === "start" && stream.match(/^%[a-z_]\w*/)) return "meta";
  }
  if (
    ch === "/" &&
    literal &&
    (before === "start" || stream.match(/^\/[^\s/=](?:\\.|[^\\/])*\//, false))
  ) {
    stream.next();
    return openQuote(state, "/", "string-2");
  }

  if (PAIRS[ch] && ch !== "<") {
    stream.next();
    state.frames.push({
      kind: "bracket",
      close: PAIRS[ch],
      indent: stream.indentation(),
      style: null,
    });
    state.before = "start";
    return null;
  }
  if (")]}".includes(ch) && ch) {
    stream.next();
    const i = findFrame(
      state,
      (frame) => frame.kind === "bracket" && frame.close === ch,
    );
    const frame = state.frames[i];
    if (frame?.kind !== "bracket") return null;
    state.frames.length = i;
    if (ch === "]" && !frame.style) stream.eat("?");
    return frame.style;
  }
  state.before = "start";
  // `%}` ends a macro tag even right after another operator.
  if (inTag(state) && stream.match(/^[-+*/<>=!&|^~]+(?=%\})/))
    return "operator";
  if (stream.match(OPERATOR)) return "operator";
  stream.next();
  return null;
}

export const crystal: StreamParser<CrystalState> = {
  name: "crystal",
  startState: () => ({
    frames: [],
    heredocs: [],
    before: "start",
    naming: false,
    indent: 0,
    continues: false,
  }),
  copyState: (state) => ({
    ...state,
    frames: [...state.frames],
    heredocs: [...state.heredocs],
  }),
  token(stream, state) {
    if (stream.sol()) {
      state.before = "start";
      state.naming = false;
      if (state.heredocs.length) {
        state.frames.push(...state.heredocs.reverse());
        state.heredocs = [];
      }
    }
    const top = state.frames.at(-1);
    if (isText(top)) return readText(stream, state, top);
    if (
      stream.sol() &&
      !state.continues &&
      !stream.match(/^\s*(?:\.\w|$)/, false)
    )
      state.indent = stream.indentation();
    const style = readCode(stream, state);
    const token = stream.current();
    if (style !== "comment" && token.trim())
      state.continues =
        token === "," ||
        token === "\\" ||
        (style === "operator" && !/^[?|]$/.test(token));
    return style;
  },
  indent(state, textAfter, cx) {
    const top = state.frames.at(-1);
    if (state.heredocs.length || isText(top)) return null;
    if (!top) return 0;
    const closes =
      top.kind === "block"
        ? /^(?:\{%-?\s*)?(?:end|else|elsif|when|in|rescue|ensure)\b/.test(
            textAfter,
          )
        : /^(?:[)\]}]|%\})/.test(textAfter);
    return closes ? top.indent : top.indent + cx.unit;
  },
  languageData: {
    commentTokens: { line: "#" },
    closeBrackets: { brackets: ["(", "[", "{", '"', "`"] },
    indentOnInput:
      /^\s*(?:[)\]}]|(?:\{%\s*)?(?:end|else|elsif|when|rescue|ensure))$/,
  },
};
