import {
  ALL_LANGUAGES,
  EXPOSED_LANGUAGES,
  resolveDisplayName,
} from "@/features/tabs/languageCatalog";
import {
  LANGUAGES,
  ALL_LANGUAGES as legacyAll,
  EXPOSED_LANGUAGES as legacyExposed,
} from "@shared/modules/editor/lib/languageDefinitions";
import { resolveDisplayName as legacyDisplayName } from "@shared/modules/editor/lib/languageResolver";
import { expect, it } from "vitest";
import catalogue from "virtual:terax-editor-language-catalog";

it("extracts the complete legacy catalogue without parser loaders", () => {
  expect(catalogue).toEqual(
    LANGUAGES.map(({ name, extensions, filenames, userSelectable }) => ({
      name,
      extensions,
      filenames,
      userSelectable,
    })),
  );
  expect(ALL_LANGUAGES).toEqual(legacyAll);
  expect(EXPOSED_LANGUAGES).toEqual(legacyExposed);
});

it("uses the same exact filename, extension, prefix and fallback labels", () => {
  const samples: (string | null)[] = [
    null,
    "",
    "notes",
    "go.mod",
    "Dockerfile.WEB",
    "file.",
  ];
  for (const language of LANGUAGES) {
    for (const ext of language.extensions)
      samples.push(`C:\\proj\\file.${ext.toUpperCase()}`);
    for (const file of language.filenames ?? [])
      samples.push(`/${file}`, `/${file}.production`, `/${file}.ts`);
  }
  for (const sample of samples)
    expect(resolveDisplayName(sample), sample ?? "(null)").toBe(
      legacyDisplayName(sample),
    );
});
