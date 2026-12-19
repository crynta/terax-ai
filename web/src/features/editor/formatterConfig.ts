import type { EditorFormatter } from "@/core/commands";
import { quoteShellArg } from "@/core/shellQuote";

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

export function buildFormatterCommand(
  formatter: ExternalFormatter,
  path: string,
  customTemplate: string,
  windows: boolean,
): string | null {
  const quoted = quoteShellArg(path, windows);
  if (formatter === "custom") {
    const template = customTemplate.trim();
    if (!template) return null;
    return template.includes("{file}")
      ? template.replace(/(["'])\{file\}\1|\{file\}/g, () => quoted)
      : `${template} ${quoted}`;
  }
  return `${FORMATTERS[formatter].command} ${quoted}`;
}
