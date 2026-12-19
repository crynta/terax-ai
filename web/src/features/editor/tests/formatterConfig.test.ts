import {
  buildFormatterCommand,
  resolveFormatter,
} from "@/features/editor/formatterConfig";
import { expect, it } from "vitest";

const posix = (path: string) =>
  buildFormatterCommand("prettier", path, "", false);
const powershell = (path: string) =>
  buildFormatterCommand("prettier", path, "", true);

it("quotes a path for the shell that runs the formatter", () => {
  expect(posix("/a b.ts")).toBe("prettier --write '/a b.ts'");
  expect(posix("/a's.ts")).toBe("prettier --write '/a'\\''s.ts'");
  expect(posix("/a\\b.ts")).toBe("prettier --write '/a'\\\\'b.ts'");
  expect(posix("/a$HOME;b")).toBe("prettier --write '/a$HOME;b'");
  expect(powershell("/a b.ts")).toBe("prettier --write '/a b.ts'");
  expect(powershell("C:\\a\\b.ts")).toBe("prettier --write 'C:\\a\\b.ts'");
  expect(powershell("/a's.ts")).toBe("prettier --write '/a''s.ts'");
});

it("prefers a language override over the global formatter", () => {
  const prefs = {
    editorFormatter: "biome",
    editorFormatterByLang: { py: "ruff", ts: "lsp" },
  } as const;
  expect(resolveFormatter("py", prefs)).toBe("ruff");
  expect(resolveFormatter("ts", prefs)).toBe("lsp");
  expect(resolveFormatter("tsx", prefs)).toBe("biome");
  expect(resolveFormatter("go", prefs)).toBe("lsp");
  expect(resolveFormatter(null, prefs)).toBe("lsp");
});

it("fills the custom template", () => {
  const custom = (template: string) =>
    buildFormatterCommand("custom", "a b.ts", template, false);
  expect(custom('fmt "{file}"')).toBe("fmt 'a b.ts'");
  expect(custom("fmt '{file}'")).toBe("fmt 'a b.ts'");
  expect(custom("  ")).toBeNull();
  expect(custom(" fmt ")).toBe("fmt 'a b.ts'");
  expect(custom("fmt {file} {file}")).toBe("fmt 'a b.ts' 'a b.ts'");
});
