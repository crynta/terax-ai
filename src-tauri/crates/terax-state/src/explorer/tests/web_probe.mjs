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
  const modules = "/src/modules/explorer/lib";
  const [
    { iconEngine },
    { explorerGitTextClass },
    { isPasteShortcut },
    { relativePath },
    { planVisibilityEdge },
  ] = await Promise.all(
    ["iconEngine", "gitStatusColor", "clipboardPaste", "contextActions", "watchRegistry"].map(
      (module) => server.ssrLoadModule(`${modules}/${module}.ts`),
    ),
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
      colors: input.statuses.map(explorerGitTextClass),
      shortcuts: input.shortcuts.map(([isMac, event]) =>
        isPasteShortcut(
          {
            key: "v",
            ctrlKey: false,
            metaKey: false,
            altKey: false,
            shiftKey: false,
            ...event,
          },
          isMac,
        ),
      ),
      visibility: input.visibility.map(([active, stale, hasRoot]) =>
        planVisibilityEdge({ active, stale, hasRoot }),
      ),
      paths: input.paths.map(([root, path]) => relativePath(root, path)),
    }),
  );
} finally {
  await server.close();
}
