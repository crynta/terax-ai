import type { EditorFormatter } from "@/core/commands";
import {
  quoteShellArg,
  shellQuoteChar,
  unescapeForShell,
} from "@/core/shellQuote";

export type ExternalFormatter = Exclude<EditorFormatter, "lsp">;

type FormatterDef = {
  label: string;
  /** In-place write command; the quoted file path is appended. */
  command: string;
  /** languageResolver ids the global default applies to; explicit
   * per-language overrides bypass this gate. */
  langs: readonly string[];
};

const FORMATTERS: Record<Exclude<ExternalFormatter, "custom">, FormatterDef> = {
  biome: {
    label: "Biome",
    command: "biome format --write",
    langs: ["js", "jsx", "ts", "tsx", "json", "css"],
  },
  prettier: {
    label: "Prettier",
    command: "prettier --write",
    langs: [
      "js",
      "jsx",
      "ts",
      "tsx",
      "json",
      "css",
      "html",
      "vue",
      "svelte",
      "md",
      "yaml",
    ],
  },
  ruff: { label: "Ruff", command: "ruff format", langs: ["py"] },
  rustfmt: {
    label: "rustfmt",
    command: "rustfmt --edition 2021",
    langs: ["rs"],
  },
  gofmt: { label: "gofmt", command: "gofmt -w", langs: ["go"] },
  "clang-format": {
    label: "clang-format",
    command: "clang-format -i",
    langs: ["c", "h", "cpp", "cc", "hpp"],
  },
  shfmt: { label: "shfmt", command: "shfmt -w", langs: ["sh", "bash", "zsh"] },
  zigfmt: { label: "zig fmt", command: "zig fmt", langs: ["zig"] },
};

type FormatterPrefs = {
  editorFormatter: EditorFormatter;
  editorFormatterByLang: Record<string, EditorFormatter>;
};

// Explicit overrides always win and always run. The global default only
// applies to languages its tool understands; anything else falls back to
// the language server so a global "biome" never chews on a .py file.
export function resolveFormatter(
  langId: string | null,
  prefs: FormatterPrefs,
): EditorFormatter {
  const override = langId ? prefs.editorFormatterByLang[langId] : undefined;
  if (override) return override;
  const global = prefs.editorFormatter;
  if (global === "lsp" || global === "custom") return global;
  return langId && FORMATTERS[global].langs.includes(langId) ? global : "lsp";
}

function fillTemplate(template: string, path: string, windows: boolean) {
  const marker = "\0";
  if (template.includes(marker)) return null;
  const command = template.replaceAll("{file}", marker);
  const escapeChar = windows ? "`" : "\\";
  let quote = "";
  let start = 0;
  let result = "";
  let position: "start" | "argument" | "groupEnd" = "start";
  let redirect = false;
  const substitutions: boolean[] = [];
  let combined = -1;
  function finish(trailing = "") {
    if (redirect || substitutions.length) return null;
    // A placeholder in a comment must not add another input to the command.
    if (command.includes(marker)) return result + trailing;
    if (position !== "argument") return null;
    const arg = quoteShellArg(path, windows);
    if (combined !== -1) {
      const before = result.slice(0, combined).trimEnd();
      return `${before} ${arg} ${result.slice(combined)}${trailing}`;
    }
    const formatted = `${result.trimEnd()} ${arg}`;
    return trailing ? `${formatted} ${trailing}` : formatted;
  }
  for (let i = 0; i <= command.length; i++) {
    const c = command[i] ?? "";
    if (c === escapeChar && quote !== "'") {
      i++;
      if (i === command.length || command[i] === marker) return null;
      continue;
    }
    const delimiter = shellQuoteChar(c, windows);
    if (quote) {
      if (!c) return null;
      if (delimiter === quote) quote = "";
    } else if (delimiter) {
      quote = delimiter;
    } else if (windows && i === start && command.startsWith("<#", i)) {
      const end = command.indexOf("#>", i + 2);
      if (end === -1) return null;
      result += command.slice(i, end + 2).replaceAll(marker, "{file}");
      start = end + 2;
      i = end + 1;
    } else if (c === "#" && i === start) {
      const end = command.indexOf("\n", i);
      if (end === -1) {
        return finish(command.slice(i).replaceAll(marker, "{file}"));
      }
      result += command.slice(i, end + 1).replaceAll(marker, "{file}");
      position = "start";
      combined = -1;
      start = end + 1;
      i = end;
    } else if (!c || /[\s;&|<>]/.test(c) || (!windows && /[()]/.test(c))) {
      const word = command.slice(start, i);
      if (!windows && c === "<" && command[i + 1] === "<") return null;
      const redirects = !windows && (c === "<" || c === ">");
      const fd = redirects && /^\d+$/.test(word);
      const assignment =
        position === "start" && !redirect && !windows
          ? (/^[A-Za-z_][A-Za-z0-9_]*=/.exec(word)?.[0] ?? "")
          : "";
      if (word.includes(marker)) {
        // PowerShell parses -Path:'value' as a named argument only if the
        // parameter name is outside the quotes.
        const prefix = windows
          ? (/^-[a-zA-Z_][a-zA-Z0-9_-]*:/.exec(word)?.[0] ?? "")
          : assignment;
        const literal = unescapeForShell(word.slice(prefix.length), windows);
        if (literal === null) return null;
        result +=
          prefix +
          quoteShellArg(
            literal.replaceAll(marker, () => path),
            windows,
          );
      } else {
        result += word;
      }
      if (word && !fd) {
        if (redirect) {
          redirect = false;
        } else if (position === "start" && !windows && word === "}") {
          position = "groupEnd";
        } else if (!assignment && (windows || word !== "{")) {
          position = "argument";
        }
      }
      if (!windows && c === "&" && command[i + 1] === ">") {
        if (combined === -1) combined = result.length;
        result += "&>";
        i++;
        if (command[i + 1] === ">") {
          result += ">";
          i++;
        }
        redirect = true;
      } else if (redirects) {
        result += c;
        const next = command[i + 1];
        if (next === ">" || next === "&" || (c === ">" && next === "|")) {
          result += next;
          i++;
        }
        redirect = true;
      } else {
        result += c;
        if (c === "(") {
          substitutions.push(word.endsWith("$"));
          position = "start";
        } else if (c === ")") {
          if (!substitutions.length) return null;
          position = substitutions.pop() ? "argument" : "groupEnd";
        } else if (/[\n;&|]/.test(c)) {
          position = "start";
          combined = -1;
        }
      }
      start = i + 1;
    }
  }
  return finish();
}

export function buildFormatterCommand(
  formatter: ExternalFormatter,
  path: string,
  customTemplate: string,
  windows: boolean,
): string | null {
  if (formatter === "custom") {
    const template = customTemplate.trim();
    return template ? fillTemplate(template, path, windows) : null;
  }
  const quoted = quoteShellArg(path, windows);
  return `${FORMATTERS[formatter].command} ${quoted}`;
}
