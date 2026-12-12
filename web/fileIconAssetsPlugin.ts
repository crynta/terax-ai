import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import type { Plugin } from "vite";
import { EXT_TO_LANGUAGE_ID } from "./src/core/file-icons/constants.ts";
import {
  fileExtensions,
  fileNames,
  languageIds,
} from "./src/core/file-icons/fileIcons.ts";
import { folderNames } from "./src/core/file-icons/folderIcons.ts";

const virtualId = "virtual:terax-file-icon-assets";
const sourcePath = createRequire(import.meta.url).resolve(
  "@iconify-json/catppuccin/icons.json",
);

type IconSet = {
  icons: Record<string, { body: string }>;
  aliases?: Record<string, { parent: string }>;
  width?: number;
  height?: number;
};

export function fileIconAssetsPlugin(): Plugin {
  const resolvedId = `\0${virtualId}`;
  const source = readFileSync(sourcePath, "utf8");
  const {
    icons,
    aliases,
    width = 16,
    height = 16,
  } = JSON.parse(source) as IconSet;
  const revision = createHash("sha256")
    .update(source)
    .digest("hex")
    .slice(0, 10);
  const directory = `assets/file-icons-${revision}/`;
  function resolve(name: string) {
    const slug = name.replaceAll("_", "-");
    if (Object.hasOwn(icons, slug)) return slug;
    const parent = aliases?.[slug]?.parent;
    return parent && Object.hasOwn(icons, parent) ? parent : null;
  }

  // Group associations by canonical image so each slug is written once.
  const files = new Map<string, [string[], string[]]>();
  const extensions = new Map<string, string>();
  for (const [ext, name] of Object.entries(fileExtensions)) {
    const slug = resolve(name);
    if (slug) extensions.set(ext, slug);
  }
  for (const [ext, id] of Object.entries(EXT_TO_LANGUAGE_ID)) {
    if (extensions.has(ext)) continue;
    const name = languageIds[id];
    const slug = name && resolve(name);
    if (slug) extensions.set(ext, slug);
  }
  for (const [name, icon] of Object.entries(fileNames)) {
    const slug = resolve(icon);
    if (!slug) continue;
    const group = files.get(slug) ?? [[], []];
    group[0].push(name);
    files.set(slug, group);
  }
  for (const [ext, slug] of extensions) {
    const group = files.get(slug) ?? [[], []];
    group[1].push(ext);
    files.set(slug, group);
  }
  const folders = new Map<string, [string | null, string | null, string[]]>();
  for (const [key, name] of Object.entries(folderNames)) {
    const group = folders.get(name) ?? [
      resolve(name),
      resolve(`${name}-open`),
      [],
    ];
    group[2].push(key);
    folders.set(name, group);
  }
  const reachable = new Set(["file", "folder", "folder-open", ...files.keys()]);
  for (const [closed, open] of folders.values()) {
    if (closed) reachable.add(closed);
    if (open) reachable.add(open);
  }
  const assets = new Map(
    Array.from(reachable, (name) => {
      const { body } = icons[name];
      return [
        `${directory}${name}.svg`,
        `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${height}">${body}</svg>`,
      ];
    }),
  );
  const metadata = `
    export const directory = import.meta.env.BASE_URL + ${JSON.stringify(directory)};
    export const files = ${JSON.stringify([...files].map(([slug, group]) => [slug, ...group]))};
    export const folders = ${JSON.stringify([...folders.values()])};
  `;

  return {
    name: "terax-file-icon-assets",
    resolveId(id) {
      if (id === virtualId) return resolvedId;
    },
    load(id) {
      if (id !== resolvedId) return;
      return metadata;
    },
    configureServer(server) {
      const prefix = server.config.base;
      server.middlewares.use((request, response, next) => {
        if (request.method !== "GET" && request.method !== "HEAD")
          return next();
        const path = request.url?.split("?", 1)[0];
        if (!path?.startsWith(prefix)) return next();
        const icon = assets.get(path.slice(prefix.length));
        if (icon === undefined) return next();
        response.setHeader("Content-Type", "image/svg+xml");
        response.setHeader("Content-Length", Buffer.byteLength(icon));
        response.end(request.method === "HEAD" ? undefined : icon);
      });
    },
    generateBundle() {
      for (const [fileName, source] of assets) {
        this.emitFile({ type: "asset", fileName, source });
      }
    },
  };
}
