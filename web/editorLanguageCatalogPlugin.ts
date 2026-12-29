import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import type { Plugin } from "vite";

const virtualId = "virtual:terax-editor-language-catalog";
const sourcePath = fileURLToPath(
  new URL("./src/features/editor/lib/languageDefinitions.ts", import.meta.url),
);

// @codemirror/legacy-modes 6.5.4. Recheck the factories before updating.
const reviewedModes = new Set([
  "b081b9f70a96a91d9a88ee62130247834348dcc9443186390a9f4b576c94a1e5", // sql
  "232a058c78968156d1df0985d481bda19ee3a191c7d562c8ba365478b1e93478", // clike
]);

export function editorLanguageCatalogPlugin(): Plugin {
  const resolvedId = `\0${virtualId}`;
  return {
    name: "editor-language-catalog",
    transform: {
      filter: { id: /\/@codemirror\/legacy-modes\/mode\/(sql|clike)\.js$/ },
      handler(code) {
        if (this.environment.mode !== "build") return;
        if (!reviewedModes.has(createHash("sha256").update(code).digest("hex")))
          return;
        // These initializers only construct parser objects and local keyword
        // tables. Let the bundler discard dialects with no editor or chat user.
        return {
          code: code
            .replace(
              /^(export const \w+ = )(sql|clike)\(\{/gm,
              "$1/* @__PURE__ */ $2({",
            )
            .replace(
              /^function (set|words)\(str\)/gm,
              "/* @__NO_SIDE_EFFECTS__ */ $&",
            ),
          map: null,
        };
      },
    },
    resolveId(id) {
      if (id === virtualId) return resolvedId;
    },
    async load(id) {
      if (id !== resolvedId) return;
      this.addWatchFile(sourcePath);
      const source = ts.createSourceFile(
        sourcePath,
        await readFile(sourcePath, "utf8"),
        ts.ScriptTarget.Latest,
        true,
      );
      const declaration = source.statements
        .filter(ts.isVariableStatement)
        .flatMap((statement) => [...statement.declarationList.declarations])
        .find(({ name }) => ts.isIdentifier(name) && name.text === "LANGUAGES");
      if (
        !declaration?.initializer ||
        !ts.isArrayLiteralExpression(declaration.initializer)
      )
        return this.error(
          "The editor language catalogue must be an array literal.",
        );

      // Emit only the serializable labels and matching rules. The web shell
      // never resolves the editor loader module or its parser dependencies.
      const entries = declaration.initializer.elements.map((entry) => {
        if (!ts.isObjectLiteralExpression(entry))
          return this.error(
            "Editor language catalogue entries must be object literals.",
          );
        const fields = entry.properties.flatMap((property) => {
          if (
            !ts.isPropertyAssignment(property) ||
            !ts.isIdentifier(property.name)
          )
            return this.error(
              "Unexpected property in the editor language catalogue.",
            );
          const { text } = property.name;
          const value = property.initializer;
          if (text === "loader") return [];
          if (
            (text === "name" && ts.isStringLiteral(value)) ||
            ((text === "extensions" || text === "filenames") &&
              ts.isArrayLiteralExpression(value) &&
              value.elements.every(ts.isStringLiteral)) ||
            (text === "userSelectable" &&
              (value.kind === ts.SyntaxKind.TrueKeyword ||
                value.kind === ts.SyntaxKind.FalseKeyword))
          )
            return [property.getText(source)];
          return this.error(
            `Unexpected editor language metadata property: ${text}`,
          );
        });
        return `{${fields.join(",")}}`;
      });
      return `export default [${entries.join(",")}];`;
    },
  };
}
