import { resolve } from "node:path";
import solid from "@solidjs/vite-plugin";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [solid(), tailwindcss()],
  publicDir: resolve(import.meta.dirname, "../public"),
  resolve: {
    alias: {
      "@": resolve(import.meta.dirname, "src"),
      "@legacy": resolve(import.meta.dirname, "../src"),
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
