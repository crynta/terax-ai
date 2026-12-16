import fs from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { defineConfig } from "vite";

const root = fileURLToPath(new URL(".", import.meta.url));
const source =
  process.env.TERAX_PROFILE_SOURCE_ROOT ?? path.resolve(root, "../..");
export default defineConfig({
  root,
  resolve: {
    alias: [
      ...(fs.existsSync(path.join(source, "web/src/features/terminal/ghostty"))
        ? [{ find: "@", replacement: path.join(source, "web/src") }]
        : [
            { find: "@/features/terminal", replacement: path.join(source, "src/modules/terminal") },
            { find: "@/core/terminalResizeGesture", replacement: path.join(source, "src/modules/terminal/lib/terminalResizeGesture") },
            { find: "@/core/windowPresentation", replacement: path.join(source, "src/modules/terminal/ghostty/windowPresentation") },
            { find: "@/core", replacement: path.join(source, "src/lib") },
            { find: "@/app/styles", replacement: path.join(source, "src/styles") },
            { find: "@", replacement: path.join(source, "src") },
          ]),
      {
        find: "@terax/ghostty-core/adapted",
        replacement: path.join(
          source,
          "packages/ghostty-core/lib/adapted/index.ts",
        ),
      },
      {
        find: "@terax/ghostty-core/protocol",
        replacement: path.join(source, "packages/ghostty-core/lib/protocol.ts"),
      },
    ],
  },
  define: { __TERAX_BENCH__: "false" },
  build: {
    target: "es2022",
    outDir: process.env.TERAX_RENDERER_DIST ?? path.join(root, "dist"),
    emptyOutDir: true,
  },
});
