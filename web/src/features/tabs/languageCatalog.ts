import type { Tab_Serialize } from "@/core/commands";
import type { MenuAction } from "@/ui/menu-items";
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

export function languageActions(
  tab: Tab_Serialize,
  all: boolean,
  toggle: () => void,
  choose: (language: string | null) => void,
): MenuAction[] {
  if (tab.kind !== "editor") return [];
  return [
    {
      id: "auto",
      label: "Auto Detect",
      file: tab.title,
      detail: `Mode: ${resolveDisplayName(tab.title)}`,
      checked: !tab.overrideLanguage,
      kind: "radio",
      select: () => choose(null),
    },
    {
      id: "language-toggle",
      label: all ? "↑ Fewer languages" : "↓ All languages",
      keepOpen: true,
      class: "text-primary/60 hover:text-primary",
      select: toggle,
    },
    { label: "Available languages", kind: "separator" },
    ...(all ? ALL_LANGUAGES : EXPOSED_LANGUAGES).map(({ ext, name }) => ({
      id: ext,
      label: name,
      file: `dummy.${ext}`,
      checked: tab.overrideLanguage === ext,
      kind: "radio" as const,
      select: () => choose(ext),
    })),
  ];
}
