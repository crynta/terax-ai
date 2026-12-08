import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import { expect, it } from "vitest";

it("serves the development app with an enforced frame-ancestors header", async () => {
  // A private cache: the shared node_modules/.vite belongs to a running dev
  // server, and overwriting its dependency metadata breaks its next page load.
  const cacheDir = await mkdtemp(path.join(tmpdir(), "terax-vite-test-"));
  const server = await createServer({
    cacheDir,
    configFile: fileURLToPath(
      new URL("../../../vite.config.ts", import.meta.url),
    ),
    logLevel: "silent",
    server: {
      host: "127.0.0.1",
      port: 0,
      strictPort: false,
      hmr: false,
      watch: null,
    },
    optimizeDeps: { noDiscovery: true, include: [] },
  });
  try {
    await server.listen();
    const address = server.httpServer?.address();
    if (!address || typeof address === "string")
      throw new Error("missing HTTP address");
    const response = await fetch(`http://127.0.0.1:${address.port}/`, {
      method: "HEAD",
    });
    expect(response.status).toBe(200);
    expect(response.headers.get("content-security-policy")).toContain(
      "frame-ancestors 'none'",
    );
  } finally {
    await server.close();
    await rm(cacheDir, { recursive: true, force: true });
  }
});
