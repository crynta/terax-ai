import { readFileSync } from "node:fs";
import { createServer } from "vite";

const input = JSON.parse(readFileSync(0, "utf8"));
const server = await createServer({
  configFile: false,
  logLevel: "silent",
  optimizeDeps: { noDiscovery: true },
  server: { middlewareMode: true, watch: null, ws: false },
});

try {
  const { iconEngine } = await server.ssrLoadModule(
    "/web/src/core/file-icons/iconEngine.ts",
  );
  const iconIds = new Map();
  function identifyIcon(url) {
    if (!iconIds.has(url)) iconIds.set(url, iconIds.size);
    return { id: iconIds.get(url), svg: url.includes("data:image/svg") };
  }

  process.stdout.write(
    JSON.stringify({
      files: input.files.map((name) => identifyIcon(iconEngine.fileIconUrl(name))),
      folders: input.folders.map(([name, expanded]) =>
        identifyIcon(iconEngine.folderIconUrl(name, expanded)),
      ),
    }),
  );
} finally {
  await server.close();
}
