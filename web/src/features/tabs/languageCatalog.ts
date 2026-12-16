import catalogue from "virtual:terax-editor-language-catalog";

export const ALL_LANGUAGES = [...catalogue]
  .sort((a, b) => a.name.localeCompare(b.name))
  .map((l) => ({ name: l.name, ext: l.extensions[0] }));

export const EXPOSED_LANGUAGES = catalogue
  .filter((l) => l.userSelectable)
  .map((l) => ({ name: l.name, ext: l.extensions[0] }));

const extensionMap = new Map<string, string>();
const filenameMap = new Map<string, string>();

for (const lang of catalogue) {
  for (const ext of lang.extensions)
    extensionMap.set(ext.toLowerCase(), lang.name);
  for (const file of lang.filenames ?? [])
    filenameMap.set(file.toLowerCase(), lang.name);
}

export function resolveDisplayName(filename: string | null): string {
  if (!filename) return "Plain Text";
  const base = filename.toLowerCase().split(/[\\/]/).at(-1) ?? "";
  const lastDot = base.lastIndexOf(".");
  const firstDot = base.indexOf(".", base.startsWith(".") ? 1 : 0);
  return (
    filenameMap.get(base) ??
    (lastDot === -1 ? undefined : extensionMap.get(base.slice(lastDot + 1))) ??
    (firstDot < 0 ? undefined : filenameMap.get(base.slice(0, firstDot))) ??
    base.charAt(0).toUpperCase() + base.slice(1)
  );
}
