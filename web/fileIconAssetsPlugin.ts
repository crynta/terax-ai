import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import type { Plugin } from "vite";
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
  const assets = new Map(
    Object.entries(icons).map(([name, { body }]) => [
      `${directory}${name}.svg`,
      `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${height}">${body}</svg>`,
    ]),
  );
  function resolve(name: string) {
    const slug = name.replaceAll("_", "-");
    if (Object.hasOwn(icons, slug)) return slug;
    const parent = aliases?.[slug]?.parent;
    return parent && Object.hasOwn(icons, parent) ? parent : null;
  }

  // Group associations by canonical image so each slug is written once.
  const files = new Map<string, [string[], string[], string[]]>();
  [fileNames, fileExtensions, languageIds].forEach((associations, index) => {
    for (const [key, name] of Object.entries(associations)) {
      const slug = resolve(name);
      if (!slug) continue;
      const group = files.get(slug) ?? [[], [], []];
      group[index].push(key);
      files.set(slug, group);
    }
  });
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
