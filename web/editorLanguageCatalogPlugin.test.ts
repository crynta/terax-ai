// @vitest-environment node
import { build } from "vite";
import { expect, it } from "vitest";
import { editorLanguageCatalogPlugin } from "./editorLanguageCatalogPlugin";

async function bundle(sql: string, clike: string, changed = false) {
  const entry = "mode-test.js";
  const result = await build({
    configFile: false,
    logLevel: "error",
    plugins: [
      {
        name: "mode-test",
        resolveId: (id) => (id.endsWith(entry) ? id : undefined),
        load: (id) =>
          id.endsWith(entry)
            ? `export { ${sql} } from "@codemirror/legacy-modes/mode/sql";
               export { ${clike} } from "@codemirror/legacy-modes/mode/clike";`
            : undefined,
        transform: (code, id) =>
          changed && id.includes("/legacy-modes/")
            ? `// changed\n${code}`
            : undefined,
      },
      editorLanguageCatalogPlugin(),
    ],
    build: { write: false, lib: { entry, formats: ["es"] } },
  });
  const built = Array.isArray(result) ? result[0] : result;
  if (!("output" in built)) throw new Error("Expected an in-memory bundle");
  return built.output[0].code;
}

it("drops only unused keyword tables and retains new consumers", async () => {
  const used = await bundle("pgSQL", "cpp");
  expect(used).not.toContain("columnfamily");
  expect(used).not.toContain("ceylon");
  const extra = await bundle("pgSQL, cassandra", "cpp, ceylon");
  expect(extra).toContain("columnfamily");
  expect(extra).toContain("ceylon");
});

it("leaves unreviewed mode sources alone", async () => {
  const code = await bundle("pgSQL", "cpp", true);
  expect(code).toContain("columnfamily");
  expect(code).toContain("ceylon");
});
