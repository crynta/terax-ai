import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { realpathSync } from "node:fs";
import { mkdir, mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { responseScript, responseStream } from "./responses.mjs";

export function isMain(meta) {
  if (meta.main !== undefined) return meta.main;
  const entry = process.argv[1];
  if (!entry) return false;
  try {
    return realpathSync.native(entry) === realpathSync.native(meta.filename);
  } catch {
    return false;
  }
}

export async function withCodexFixture(script, run) {
  const steps = [...script];
  const streaming = steps.every((s) => s === "stream" || s === "stall");
  if (!steps.length || steps.length > 128 || (!streaming &&
      steps.some((s) => !["complete", "fail", "hold", "challenge", "receipt"].includes(s)))) {
    throw new Error("Invalid response script");
  }

  const prefix = "/" + randomUUID() + "/v1";
  const responses = streaming ? responseScript(steps) : null;
  let consumed = 0;
  let challenge;
  const server = createServer((req, res) => {
    res.setHeader("Connection", "close");
    if (req.method !== "POST" || req.url !== prefix + "/responses" || req.headers.origin) {
      res.writeHead(404).end();
      return;
    }
    // Only the Responses steps need a bounded JSON body. No client bytes are echoed.
    const chunks = responses ? [] : null;
    const expected = steps[consumed] === "receipt" && challenge
      ? Buffer.from(JSON.stringify({ input: challenge })) : null;
    const position = consumed;
    let matches = true;
    let bytes = 0;
    req.on("data", (chunk) => {
      if (expected && !chunk.equals(expected.subarray(bytes, bytes + chunk.length))) matches = false;
      bytes += chunk.length;
      if (bytes > 128 * 1024) req.destroy();
      else chunks?.push(chunk);
    });
    req.on("end", () => {
      if (!bytes || bytes > 128 * 1024 || consumed === steps.length || position !== consumed ||
          (responses && !responses.serve(position, req.headers, chunks, res))) {
        res.writeHead(400).end();
        return;
      }
      const step = steps[consumed];
      if (step === "receipt" && (!expected || !matches || bytes !== expected.length)) {
        res.writeHead(400).end();
        return;
      }
      consumed++;
      if (responses) return;
      if (step === "challenge") challenge = randomUUID();
      if (step === "fail") {
        res.writeHead(400, { "Content-Type": "application/json" });
        res.end('{"error":{"message":"fixture failure","type":"invalid_request_error"}}');
        return;
      }
      res.writeHead(200, { "Content-Type": "text/event-stream" });
      if (step === "hold") res.flushHeaders();
      else if (step === "challenge" || step === "receipt") res.end(responseStream(consumed, challenge));
      else res.end(responseStream(consumed));
    });
  });
  server.maxConnections = 4;
  server.setTimeout(5000, (socket) => socket.destroy());
  server.on("clientError", (_, socket) => socket.destroy());

  const root = await mkdtemp(join(tmpdir(), "terax-codex-"));
  try {
    const cwd = join(root, "synthetic project");
    const home = join(root, "home");
    const env = {
      HOME: home, USERPROFILE: home, CODEX_HOME: join(home, ".codex"),
      APPDATA: join(home, "roaming"), LOCALAPPDATA: join(home, "local"),
      TEMP: join(root, "temp"), TMP: join(root, "temp"),
    };
    for (const dir of new Set([cwd, ...Object.values(env)])) {
      await mkdir(dir, { recursive: true, mode: 0o700 });
    }
    if (process.platform === "win32") env.SystemRoot = process.env.SystemRoot;
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    const baseUrl = "http://127.0.0.1:" + server.address().port + prefix;
    await run({ cwd, env, baseUrl, responseTrace: responses?.trace });
    return { served: consumed, remaining: steps.length - consumed };
  } finally {
    if (server.listening) {
      const closed = once(server, "close");
      server.close();
      server.closeAllConnections();
      await closed;
    }
    await rm(root, { recursive: true, force: true, maxRetries: 3 });
  }
}
