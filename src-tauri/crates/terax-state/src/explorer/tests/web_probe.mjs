import { readFileSync } from "node:fs";
import { createServer } from "vite";

const input = JSON.parse(readFileSync(0, "utf8"));
const server = await createServer({
  root: "web",
  logLevel: "silent",
  optimizeDeps: { noDiscovery: true },
  server: { middlewareMode: true, watch: null, ws: false },
});

try {
  const { iconEngine } = await server.ssrLoadModule(
    "/src/core/file-icons/iconEngine.ts",
  );
  process.stdout.write(
    JSON.stringify({
      files: input.files.map(iconEngine.fileIconUrl),
      folders: input.folders.map(([name, expanded]) =>
        iconEngine.folderIconUrl(name, expanded),
      ),
    }),
  );
} finally {
  await server.close();
}
