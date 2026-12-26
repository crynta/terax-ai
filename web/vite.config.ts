import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import solid from "@solidjs/vite-plugin";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vitest/config";
import { editorLanguageCatalogPlugin } from "./editorLanguageCatalogPlugin.ts";
import { fileIconAssetsPlugin } from "./fileIconAssetsPlugin.ts";

const root = import.meta.dirname;
const host = process.env.TAURI_DEV_HOST;
const bench = process.env.TERAX_BENCH === "1";
if (bench) {
  const config = JSON.parse(
    readFileSync(resolve(root, "../src-tauri/tauri.conf.json"), "utf8"),
  );
  const identifier = process.env.TERAX_BENCH_IDENTIFIER;
  if (!identifier || identifier === config.identifier) {
    throw new Error(
      "TERAX_BENCH=1 needs its own TERAX_BENCH_IDENTIFIER. Run scripts/app-lab/run.py.",
    );
  }
}

export default defineConfig(async () => ({
  root,
  plugins: [
    editorLanguageCatalogPlugin(),
    fileIconAssetsPlugin(),
    solid(),
    tailwindcss(),
    ...(process.env.INSPECT === "true"
      ? [(await import("vite-plugin-inspect")).default()]
      : []),
    ...(process.env.ANALYZE === "true"
      ? [
          (await import("rollup-plugin-visualizer")).visualizer({
            filename: "stats.html",
            gzipSize: true,
            brotliSize: true,
          }),
        ]
      : []),
  ],
  define: { __TERAX_BENCH__: JSON.stringify(bench) },
  publicDir: resolve(root, "../public"),
  resolve: {
    alias: {
      "@": resolve(root, "src"),
      "vscode-languageserver-protocol": resolve(
        root,
        "src/features/lsp/lib/protocolShim.ts",
      ),
    },
  },
  clearScreen: false,
  server: {
    headers: { "Content-Security-Policy": "frame-ancestors 'none'" },
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
  },
  build: {
    target:
      process.env.TAURI_ENV_PLATFORM === "windows" ? "chrome120" : "es2022",
    outDir: resolve(root, "../dist"),
    emptyOutDir: true,
    rolldownOptions: {
      input: {
        main: resolve(root, "index.html"),
        settings: resolve(root, "settings.html"),
      },
      output: {
        // Group icons used by several lazy panes. Keep eager icons split by
        // entry so opening one window never pulls in the other window’s icons.
        codeSplitting: {
          groups: [
            {
              name: "startup-icons",
              test: /[\\/]@hugeicons[\\/]core-free-icons[\\/]/,
              tags: ["$initial" as const],
              priority: 2,
              minShareCount: 3,
              entriesAware: true,
            },
            {
              name: "shared-icons",
              test: /[\\/]@hugeicons[\\/]core-free-icons[\\/]/,
              minShareCount: 3,
            },
          ],
        },
        chunkFileNames(chunk: { moduleIds: readonly string[] }) {
          return chunk.moduleIds.some((id) =>
            id.endsWith("/ghostty/ghosttySession.ts"),
          )
            ? "assets/ghosttySession-[hash].js"
            : "assets/[name]-[hash].js";
        },
      },
      treeshake: {
        manualPureFunctions: ["console.debug", "console.info", "console.trace"],
      },
    },
  },
  test: { environment: "jsdom" },
}));
