import { expect, it } from "vitest";
import { buildFormatterCommand, resolveFormatter } from "../formatterConfig";

it("uses the language override before checking the default formatter", () => {
  const prefs = {
    editorFormatter: "biome",
    editorFormatterByLang: { py: "ruff", ts: "lsp" },
  } as const;
  expect(resolveFormatter("py", prefs)).toBe("ruff");
  expect(resolveFormatter("ts", prefs)).toBe("lsp");
  expect(resolveFormatter("tsx", prefs)).toBe("biome");
  expect(resolveFormatter("go", prefs)).toBe("lsp");
  expect(resolveFormatter(null, prefs)).toBe("lsp");
  expect(resolveFormatter(null, { ...prefs, editorFormatter: "custom" })).toBe(
    "custom",
  );
});

it("quotes file names for the shell that will run the formatter", () => {
  expect(
    buildFormatterCommand("prettier", "/src/it's here.ts", "", false),
  ).toBe("prettier --write '/src/it'\\''s here.ts'");
  expect(buildFormatterCommand("prettier", "C:\\it's here.ts", "", true)).toBe(
    "prettier --write 'C:\\it''s here.ts'",
  );
});

it("handles an empty template, repeated placeholders and an implicit final argument", () => {
  const custom = (template: string) =>
    buildFormatterCommand("custom", "my file.ts", template, false);
  expect(custom('fmt "{file}"')).toBe("fmt 'my file.ts'");
  expect(custom("fmt '{file}'")).toBe("fmt 'my file.ts'");
  expect(custom("  ")).toBeNull();
  expect(custom(" fmt --write ")).toBe("fmt --write 'my file.ts'");
  expect(custom("fmt --name {file} {file}")).toBe(
    "fmt --name 'my file.ts' 'my file.ts'",
  );
});
