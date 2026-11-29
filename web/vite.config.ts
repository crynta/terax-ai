import { resolve } from "node:path";
import solid from "@solidjs/vite-plugin";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vitest/config";
import { editorLanguageCatalogPlugin } from "./editorLanguageCatalogPlugin.ts";

export default defineConfig({
  define: { __TERAX_BENCH__: JSON.stringify(process.env.TERAX_BENCH === "1") },
  plugins: [editorLanguageCatalogPlugin(), solid(), tailwindcss()],
  server: { headers: { "Content-Security-Policy": "frame-ancestors 'none'" } },
  publicDir: resolve(import.meta.dirname, "../public"),
  resolve: {
    tsconfigPaths: true,
  },
  build: {
    rolldownOptions: {
      input: [
        resolve(import.meta.dirname, "index.html"),
        resolve(import.meta.dirname, "settings.html"),
      ],
    },
  },
  test: {
    environment: "jsdom",
  },
});
