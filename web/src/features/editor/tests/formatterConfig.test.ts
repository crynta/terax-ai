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

it.each([false, true])(
  "quotes complete literal arguments (Windows %s)",
  (windows) => {
    const custom = (template: string) =>
      buildFormatterCommand("custom", "été $&.ts", template, windows);
    expect(custom('fmt ""{file}""')).toBe("fmt 'été $&.ts'");
    expect(custom('fmt "left"{file}"right"')).toBe("fmt 'leftété $&.tsright'");
    expect(custom('fmt "dir/{file}"')).toBe("fmt 'dir/été $&.ts'");
    expect(custom('fmt --path="{file}"')).toBe("fmt '--path=été $&.ts'");
    expect(custom('fmt "{file} and {file}"')).toBe(
      "fmt 'été $&.ts and été $&.ts'",
    );
    expect(custom('fmt "editor name" {file}')).toBe(
      "fmt \"editor name\" 'été $&.ts'",
    );
    expect(custom('fmt "unfinished {file}')).toBeNull();
    expect(custom('fmt "unfinished')).toBeNull();
    expect(custom(windows ? "fmt `" : "fmt \\")).toBeNull();
    expect(custom('fmt "$folder/{file}"')).toBeNull();
    expect(custom(windows ? "fmt `{file}" : "fmt \\{file}")).toBeNull();
  },
);

it.each([false, true])(
  "leaves comments alone and resumes on the next line (Windows %s)",
  (windows) => {
    const custom = (template: string) =>
      buildFormatterCommand("custom", "my file.ts", template, windows);
    expect(custom("fmt {file} # don't")).toBe("fmt 'my file.ts' # don't");
    expect(custom("# don't touch {file}\nfmt {file}")).toBe(
      "# don't touch {file}\nfmt 'my file.ts'",
    );
    expect(custom('fmt "# {file}"')).toBe("fmt '# my file.ts'");
    expect(custom("fmt tag#{file}")).toBe("fmt 'tag#my file.ts'");
    expect(custom("fmt only.ts # {file}")).toBe("fmt only.ts # {file}");
    expect(custom("# {file}\nfmt only.ts")).toBe("# {file}\nfmt only.ts");
    expect(custom("fmt # reason")).toBe("fmt 'my file.ts' # reason");
  },
);

it("preserves POSIX groups around a formatter", () => {
  const custom = (template: string) =>
    buildFormatterCommand("custom", "my file.ts", template, false);
  expect(custom("(fmt {file})")).toBe("(fmt 'my file.ts')");
  expect(custom("fmt '({file})'")).toBe("fmt '(my file.ts)'");
});

it("preserves PowerShell block comments without substituting their contents", () => {
  const custom = (template: string) =>
    buildFormatterCommand("custom", "my file.ts", template, true);
  expect(custom("fmt <# reason #> {file}")).toBe(
    "fmt <# reason #> 'my file.ts'",
  );
  expect(custom("fmt <# it's\n{file} #> {file}")).toBe(
    "fmt <# it's\n{file} #> 'my file.ts'",
  );
  expect(custom("fmt only.ts <# {file} #>")).toBe("fmt only.ts <# {file} #>");
  expect(custom("fmt <# unfinished {file}")).toBeNull();
  expect(custom('fmt "<# {file} #>"')).toBe("fmt '<# my file.ts #>'");
});

it("keeps POSIX assignments after a leading redirection", () => {
  for (const prefix of [
    ">log",
    "2>> errors",
    "< input >log",
    "2>&1",
    "3<> rw",
  ]) {
    expect(
      buildFormatterCommand(
        "custom",
        "my file.ts",
        `${prefix} FILE={file} fmt`,
        false,
      ),
    ).toBe(`${prefix} FILE='my file.ts' fmt`);
  }
  expect(
    buildFormatterCommand("custom", "file.ts", "fmt > log FILE={file}", false),
  ).toBe("fmt > log 'FILE=file.ts'");
});

it("requires a placeholder for a trailing shell group", () => {
  const custom = (template: string) =>
    buildFormatterCommand("custom", "file.ts", template, false);
  for (const group of ["{ fmt; }", "(fmt)", "(fmt) >log", "{ fmt; } # note"]) {
    expect(custom(group)).toBeNull();
  }
  for (const arg of ["end}", "'end)'", "end\\)", "}"]) {
    expect(custom(`fmt ${arg}`)).toBe(`fmt ${arg} 'file.ts'`);
  }
  expect(custom("(fmt) && other")).toBe("(fmt) && other 'file.ts'");
});

it("keeps a final substitution in argument position", () => {
  const custom = (template: string) =>
    buildFormatterCommand("custom", "my file.ts", template, false);
  for (const arg of ["$(printf %s --write)", "$(echo $(echo --write))"]) {
    expect(custom(`fmt ${arg}`)).toBe(`fmt ${arg} 'my file.ts'`);
  }
  expect(custom("(fmt $(echo --write))")).toBeNull();
  expect(custom("fmt $(echo --write")).toBeNull();
});

it("puts the implicit argument before combined output redirections", () => {
  for (const op of ["&>", "&>>"]) {
    expect(
      buildFormatterCommand("custom", "my file.ts", `fmt ${op}log`, false),
    ).toBe(`fmt 'my file.ts' ${op}log`);
  }
});

it("requires a literal POSIX argument instead of a here-document", () => {
  const custom = (template: string) =>
    buildFormatterCommand("custom", "my file.ts", template, false);
  expect(custom("fmt <<END\n{file}\nEND")).toBeNull();
  expect(custom("fmt <<-END\ntext\nEND")).toBeNull();
  expect(custom("fmt '<<' {file}")).toBe("fmt '<<' 'my file.ts'");
});

it("keeps POSIX assignments only in command position", () => {
  const custom = (template: string) =>
    buildFormatterCommand("custom", "my file.ts", template, false);
  expect(custom('LANG=C FILE="{file}" wrapper')).toBe(
    "LANG=C FILE='my file.ts' wrapper",
  );
  expect(custom("fmt FILE={file}")).toBe("fmt 'FILE=my file.ts'");
  expect(custom('{ FILE="{file}" wrapper; }')).toBe(
    "{ FILE='my file.ts' wrapper; }",
  );
  expect(custom("fmt { FILE={file}")).toBe("fmt { 'FILE=my file.ts'");
  expect(custom("fmt && FILE={file} wrapper")).toBe(
    "fmt && FILE='my file.ts' wrapper",
  );
  expect(custom('DIR="$HOME/{file}" wrapper')).toBeNull();
});

it("keeps PowerShell named parameters outside the quoted value", () => {
  const custom = (template: string) =>
    buildFormatterCommand("custom", "it's here.ts", template, true);
  expect(custom("fmt -Path:{file}")).toBe("fmt -Path:'it''s here.ts'");
  expect(custom('fmt -LiteralPath:"{file}"')).toBe(
    "fmt -LiteralPath:'it''s here.ts'",
  );
  expect(custom('fmt "-Path:{file}"')).toBe("fmt '-Path:it''s here.ts'");
  expect(custom("fmt -Output:sub/{file}")).toBe(
    "fmt -Output:'sub/it''s here.ts'",
  );
});
