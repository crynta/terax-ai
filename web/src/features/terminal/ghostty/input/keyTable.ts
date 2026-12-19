import { Key } from "@terax/ghostty-core/protocol";

/**
 * Physical key (`KeyboardEvent.code`) to the Ghostty key it encodes as.
 * The runs follow the enum's order (A to Z, ZERO to NINE, KP_0 to KP_9,
 * F1 to F24). keyTable.test.ts pins every entry.
 */
export const KEY_MAP: Readonly<Record<string, Key>> = (() => {
  const keys: Record<string, Key> = {
    Backquote: Key.GRAVE,
    Backslash: Key.BACKSLASH,
    BracketLeft: Key.BRACKET_LEFT,
    BracketRight: Key.BRACKET_RIGHT,
    Comma: Key.COMMA,
    Equal: Key.EQUAL,
    IntlBackslash: Key.INTL_BACKSLASH,
    Minus: Key.MINUS,
    Period: Key.PERIOD,
    Quote: Key.QUOTE,
    Semicolon: Key.SEMICOLON,
    Slash: Key.SLASH,
    Backspace: Key.BACKSPACE,
    Enter: Key.ENTER,
    Space: Key.SPACE,
    Tab: Key.TAB,
    Delete: Key.DELETE,
    End: Key.END,
    Home: Key.HOME,
    Insert: Key.INSERT,
    PageDown: Key.PAGE_DOWN,
    PageUp: Key.PAGE_UP,
    ArrowDown: Key.DOWN,
    ArrowLeft: Key.LEFT,
    ArrowRight: Key.RIGHT,
    ArrowUp: Key.UP,
    Escape: Key.ESCAPE,
    NumpadAdd: Key.KP_PLUS,
    NumpadDecimal: Key.KP_PERIOD,
    NumpadDivide: Key.KP_DIVIDE,
    NumpadEnter: Key.KP_ENTER,
    NumpadEqual: Key.KP_EQUAL,
    NumpadMultiply: Key.KP_MULTIPLY,
    NumpadSubtract: Key.KP_MINUS,
    AltLeft: Key.ALT_LEFT,
    AltRight: Key.ALT_RIGHT,
    ControlLeft: Key.CONTROL_LEFT,
    ControlRight: Key.CONTROL_RIGHT,
    MetaLeft: Key.META_LEFT,
    MetaRight: Key.META_RIGHT,
    ShiftLeft: Key.SHIFT_LEFT,
    ShiftRight: Key.SHIFT_RIGHT,
  };
  for (let i = 0; i < 26; i++)
    keys[`Key${String.fromCharCode(65 + i)}`] = (Key.A + i) as Key;
  for (let i = 0; i < 10; i++) {
    keys[`Digit${i}`] = (Key.ZERO + i) as Key;
    keys[`Numpad${i}`] = (Key.KP_0 + i) as Key;
  }
  for (let i = 0; i < 24; i++) keys[`F${i + 1}`] = (Key.F1 + i) as Key;
  return keys;
})();

/** US-layout `[unshifted, shifted]` characters of the punctuation keys. */
const SYMBOL_PAIRS: Readonly<Record<string, string>> = {
  Backquote: "`~",
  Backslash: "\\|",
  BracketLeft: "[{",
  BracketRight: "]}",
  Comma: ",<",
  Equal: "=+",
  IntlBackslash: "\\|",
  Minus: "-_",
  Period: ".>",
  Quote: "'\"",
  Semicolon: ";:",
  Slash: "/?",
};

const SHIFTED_DIGITS = ")!@#$%^&*(";

/**
 * With Num Lock off the numpad is a navigation cluster and the DOM names the
 * key it stands for in `key` (Numpad1 is End, Numpad2 ArrowDown); the physical
 * code alone would send the digit the user did not press. Shift inverts Num
 * Lock, so a named digit still types the keypad key.
 */
const NUMPAD_FUNCTION_KEYS: Readonly<Record<string, Key>> = {
  ArrowUp: Key.UP,
  ArrowDown: Key.DOWN,
  ArrowLeft: Key.LEFT,
  ArrowRight: Key.RIGHT,
  Home: Key.HOME,
  End: Key.END,
  PageUp: Key.PAGE_UP,
  PageDown: Key.PAGE_DOWN,
  Insert: Key.INSERT,
  Delete: Key.DELETE,
  Clear: Key.NUMPAD_BEGIN,
  Begin: Key.NUMPAD_BEGIN,
};

export function numpadFunctionKey(
  event: Pick<KeyboardEvent, "key" | "code">,
): Key | null {
  if (!event.code.startsWith("Numpad")) return null;
  return NUMPAD_FUNCTION_KEYS[event.key] ?? null;
}

/**
 * Kitty's key code for a text key: the character the key types with no
 * modifier. Only `event.key` and the physical code are known here, so
 * punctuation and digits are recovered for US-layout pairs and everything else
 * falls back to the lower-cased character itself.
 */
export function unshiftedCodepoint(
  event: Pick<KeyboardEvent, "key" | "code" | "shiftKey">,
): number {
  const character = event.key.toLowerCase().codePointAt(0) ?? 0;
  if (event.key.length === 1 && character >= 32 && character !== 127) {
    if (event.shiftKey) {
      const pair = SYMBOL_PAIRS[event.code];
      if (pair?.[1] === event.key) return pair.charCodeAt(0);
      if (event.code.startsWith("Digit") && event.code.length === 6) {
        const digit = event.code.charCodeAt(5) - 48;
        if (SHIFTED_DIGITS[digit] === event.key) return digit + 48;
      }
    }
    return character;
  }
  return event.code.startsWith("Key") && event.code.length === 4
    ? event.code.toLowerCase().charCodeAt(3)
    : 0;
}

/**
 * The text a key types on a US layout with Option acting as Meta: macOS
 * rewrites `event.key` for Option (`å`, `∫`, dead keys), the physical code
 * survives.
 */
export function baseTextForCode(
  code: string,
  shiftKey: boolean,
): string | null {
  if (code.length === 4 && code.startsWith("Key")) {
    const letter = code[3].toLowerCase();
    return shiftKey ? letter.toUpperCase() : letter;
  }
  if (code.length === 6 && code.startsWith("Digit")) {
    const digit = code.charCodeAt(5) - 48;
    return shiftKey ? SHIFTED_DIGITS[digit] : code[5];
  }
  if (code === "Space") return " ";
  const pair = SYMBOL_PAIRS[code];
  return pair ? pair[shiftKey ? 1 : 0] : null;
}
