import { directory, files, folders } from "virtual:terax-file-icon-assets";
import { EXT_TO_LANGUAGE_ID } from "./constants";

const fileNames = new Map<string, string>();
const fileExtensions = new Map<string, string>();
const languageIds = new Map<string, string>();
const folderNames = new Map<string, [string | null, string | null]>();

for (const [slug, names, extensions, languages] of files) {
  for (const name of names) fileNames.set(name, slug);
  for (const ext of extensions) fileExtensions.set(ext, slug);
  for (const id of languages) languageIds.set(id, slug);
}
for (const [closed, open, names] of folders) {
  for (const name of names) folderNames.set(name, [closed, open]);
}

function iconUrl(slug: string) {
  return `${directory}${slug}.svg`;
}

export const iconEngine = {
  fileIconUrl(name: string) {
    const lower = name.toLowerCase();
    const byName = fileNames.get(lower);
    if (byName) return iconUrl(byName);

    let dot = lower.indexOf(".");
    while (dot !== -1 && dot < lower.length - 1) {
      const ext = lower.slice(dot + 1);
      const slug =
        fileExtensions.get(ext) || languageIds.get(EXT_TO_LANGUAGE_ID[ext]);
      if (slug) return iconUrl(slug);
      dot = lower.indexOf(".", dot + 1);
    }
    return iconUrl("file");
  },

  folderIconUrl(name: string, expanded: boolean) {
    return iconUrl(
      folderNames.get(name.toLowerCase())?.[expanded ? 1 : 0] ??
        (expanded ? "folder-open" : "folder"),
    );
  },
};

export type IconEngine = typeof iconEngine;
