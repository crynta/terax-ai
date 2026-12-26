import { fileURLToPath } from "node:url";
import path from "node:path";
import { defineConfig } from "vite";
const root = fileURLToPath(new URL(".", import.meta.url));
const windows = process.env.TERAX_SMOKE_WINDOWS === "1";
export default defineConfig({
  root,
  resolve: {
    alias: {
      "@": path.resolve(root, process.env.TERAX_SMOKE_DRIVER === "driver-old.ts" ? "../../src" : "../../web/src"),
      // driver-new.ts targets the multiplexed stream, driver-old.ts the
      // per-terminal channels of the previous transport.
      "virtual:historical-pty-bridge": path.resolve(root, "../../src/modules/terminal/lib/pty-bridge"),
      "@smoke-driver": path.resolve(root, process.env.TERAX_SMOKE_DRIVER ?? "driver-new.ts"),
      "@smoke-scenarios": path.resolve(root, windows ? "windows.ts" : "scenarios.ts"),
    },
  },
  define: {
    __SMOKE_WINDOWS__: JSON.stringify(windows),
    __SMOKE_BASE_URL__: JSON.stringify(process.env.TERAX_SMOKE_BASE_URL),
    __SMOKE_IDLE_MS__: JSON.stringify(Number(process.env.TERAX_SMOKE_IDLE_MS ?? 35000)),
    __SMOKE_FAST__: JSON.stringify(process.env.TERAX_SMOKE_FAST === "1"),
    __SMOKE_ONLY__: JSON.stringify(process.env.TERAX_SMOKE_ONLY ?? ""),
    __SMOKE_SPIN_SECONDS__: JSON.stringify(Number(process.env.TERAX_SMOKE_SPIN_SECONDS ?? 5)),
  },
  build: {
    target: "es2022",
    outDir: process.env.TERAX_SMOKE_DIST,
    emptyOutDir: true,
  },
});
