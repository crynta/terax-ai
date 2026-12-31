import { MIN_TERMINAL_GLASS } from "./terminalGlass";
import type {
  Theme,
  ThemeColors,
  ThemeVariant,
  TerminalPalette,
} from "./types";

export type ValidationResult =
  | { ok: true; theme: Theme }
  | { ok: false; error: string };

const COLOR_KEYS: readonly (keyof ThemeColors)[] = [
  "background",
  "foreground",
  "card",
  "cardForeground",
  "popover",
  "popoverForeground",
  "primary",
  "primaryForeground",
  "secondary",
  "secondaryForeground",
  "muted",
  "mutedForeground",
  "accent",
  "accentForeground",
  "destructive",
  "border",
  "input",
  "ring",
  "sidebar",
  "sidebarForeground",
  "sidebarPrimary",
  "sidebarPrimaryForeground",
  "sidebarAccent",
  "sidebarAccentForeground",
  "sidebarBorder",
  "sidebarRing",
  "radius",
];

const ID_RE = /^[a-z0-9][a-z0-9-]{1,63}$/;
const TERMINAL_FONT_WEIGHTS = new Set([
  "normal",
  "bold",
  "100",
  "200",
  "300",
  "400",
  "500",
  "600",
  "700",
  "800",
  "900",
]);
const TERMINAL_FONT_SIZE_MIN = 8;
const TERMINAL_FONT_SIZE_MAX = 32;

function isObj(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function isStr(v: unknown): v is string {
  return typeof v === "string";
}

function parseColors(raw: unknown, path: string): ThemeColors | string {
  if (raw === undefined) return {};
  if (!isObj(raw)) return `${path} must be an object`;
  const out: ThemeColors = {};
  for (const k of Object.keys(raw)) {
    if (!(COLOR_KEYS as string[]).includes(k)) {
      return `${path}.${k} is not a recognized color key`;
    }
    const v = raw[k];
    if (!isStr(v) || v.length === 0)
      return `${path}.${k} must be a non-empty string`;
    out[k as keyof ThemeColors] = v;
  }
  return out;
}

function parseTerminal(raw: unknown, path: string): TerminalPalette | string {
  if (raw === undefined) return {};
  if (!isObj(raw)) return `${path} must be an object`;
  const out: TerminalPalette = {};
  if (raw.background !== undefined) {
    if (!isStr(raw.background)) return `${path}.background must be a string`;
    out.background = raw.background;
  }
  if (raw.foreground !== undefined) {
    if (!isStr(raw.foreground)) return `${path}.foreground must be a string`;
    out.foreground = raw.foreground;
  }
  if (raw.cursor !== undefined) {
    if (!isStr(raw.cursor)) return `${path}.cursor must be a string`;
    out.cursor = raw.cursor;
  }
  if (raw.cursorAccent !== undefined) {
    if (!isStr(raw.cursorAccent))
      return `${path}.cursorAccent must be a string`;
    out.cursorAccent = raw.cursorAccent;
  }
  if (raw.selection !== undefined) {
    if (!isStr(raw.selection)) return `${path}.selection must be a string`;
    out.selection = raw.selection;
  }
  if (raw.fontFamily !== undefined) {
    if (!isStr(raw.fontFamily) || raw.fontFamily.trim().length === 0) {
      return `${path}.fontFamily must be a non-empty string`;
    }
    out.fontFamily = raw.fontFamily.trim();
  }
  if (raw.fontWeight !== undefined) {
    if (!isStr(raw.fontWeight) || !TERMINAL_FONT_WEIGHTS.has(raw.fontWeight)) {
      return `${path}.fontWeight must be normal, bold, or a weight from 100 to 900`;
    }
    out.fontWeight = raw.fontWeight;
  }
  if (raw.fontSize !== undefined) {
    if (
      typeof raw.fontSize !== "number" ||
      !Number.isInteger(raw.fontSize) ||
      raw.fontSize < TERMINAL_FONT_SIZE_MIN ||
      raw.fontSize > TERMINAL_FONT_SIZE_MAX
    ) {
      return `${path}.fontSize must be an integer from ${TERMINAL_FONT_SIZE_MIN} to ${TERMINAL_FONT_SIZE_MAX}`;
    }
    out.fontSize = raw.fontSize;
  }
  if (raw.ansi !== undefined) {
    if (!Array.isArray(raw.ansi) || raw.ansi.length !== 16) {
      return `${path}.ansi must be an array of 16 strings`;
    }
    for (let i = 0; i < 16; i++) {
      if (!isStr(raw.ansi[i])) return `${path}.ansi[${i}] must be a string`;
    }
    out.ansi = raw.ansi as unknown as TerminalPalette["ansi"];
  }
  return out;
}

function parseVariant(raw: unknown, path: string): ThemeVariant | string {
  if (!isObj(raw)) return `${path} must be an object`;
  const colors = parseColors(raw.colors, `${path}.colors`);
  if (typeof colors === "string") return colors;
  const terminal = parseTerminal(raw.terminal, `${path}.terminal`);
  if (typeof terminal === "string") return terminal;
  return { colors, terminal };
}

export function validateTheme(raw: unknown): ValidationResult {
  if (!isObj(raw)) return { ok: false, error: "Theme must be a JSON object" };
  if (!isStr(raw.id) || !ID_RE.test(raw.id)) {
    return { ok: false, error: "id must be a kebab-case string (a-z, 0-9, -)" };
  }
  if (!isStr(raw.name) || raw.name.trim().length === 0) {
    return { ok: false, error: "name must be a non-empty string" };
  }
  if (!isObj(raw.variants))
    return { ok: false, error: "variants must be an object" };
  const light =
    raw.variants.light === undefined
      ? undefined
      : parseVariant(raw.variants.light, "variants.light");
  if (typeof light === "string") return { ok: false, error: light };
  const dark =
    raw.variants.dark === undefined
      ? undefined
      : parseVariant(raw.variants.dark, "variants.dark");
  if (typeof dark === "string") return { ok: false, error: dark };
  const variants =
    light && dark
      ? { light, dark }
      : light
        ? { light }
        : dark
          ? { dark }
          : null;
  if (!variants) {
    return {
      ok: false,
      error: "variants must contain at least one of: light, dark",
    };
  }
  const theme: Theme = {
    id: raw.id,
    name: raw.name.trim(),
    variants,
  };
  if (isStr(raw.author)) theme.author = raw.author;
  if (isStr(raw.description)) theme.description = raw.description;
  if (isObj(raw.editorTheme)) {
    const et: Theme["editorTheme"] = {};
    if (isStr(raw.editorTheme.light)) et.light = raw.editorTheme.light;
    if (isStr(raw.editorTheme.dark)) et.dark = raw.editorTheme.dark;
    if (et.light || et.dark) theme.editorTheme = et;
  }
  if (raw.vibrancy !== undefined) {
    if (!isObj(raw.vibrancy))
      return { ok: false, error: "vibrancy must be an object" };
    const sidebar = raw.vibrancy.sidebar;
    if (sidebar !== undefined && typeof sidebar !== "boolean")
      return { ok: false, error: "vibrancy.sidebar must be a boolean" };
    const terminal = raw.vibrancy.terminal;
    if (
      terminal !== undefined &&
      (typeof terminal !== "number" ||
        !Number.isFinite(terminal) ||
        terminal < MIN_TERMINAL_GLASS ||
        terminal > 1)
    )
      return {
        ok: false,
        error: `vibrancy.terminal must be a number from ${MIN_TERMINAL_GLASS} to 1`,
      };
    const vibrancy: NonNullable<Theme["vibrancy"]> = {};
    if (sidebar) vibrancy.sidebar = sidebar;
    if (terminal !== undefined && terminal < 1) vibrancy.terminal = terminal;
    if (vibrancy.sidebar || vibrancy.terminal !== undefined)
      theme.vibrancy = vibrancy;
  }
  return { ok: true, theme };
}
