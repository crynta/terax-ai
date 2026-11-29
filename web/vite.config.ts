import { resolve } from "node:path";
import solid from "@solidjs/vite-plugin";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vitest/config";
import { editorLanguageCatalogPlugin } from "./editorLanguageCatalogPlugin.ts";

export default defineConfig({
  plugins: [editorLanguageCatalogPlugin(), solid(), tailwindcss()],
  server: { headers: { "Content-Security-Policy": "frame-ancestors 'none'" } },
  publicDir: resolve(import.meta.dirname, "../public"),
  resolve: {
    alias: {
      "@/lib/fonts": resolve(import.meta.dirname, "../src/lib/fonts.ts"),
      "@": resolve(import.meta.dirname, "src"),
      "@shared": resolve(import.meta.dirname, "../src"),
    },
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
