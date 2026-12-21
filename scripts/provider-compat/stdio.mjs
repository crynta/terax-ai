import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { codexTrace } from "./codex.mjs";
import { isMain, withCodexFixture } from "./fixture.mjs";
import { fixtureText } from "./scenario.mjs";

function check(valid) {
  if (!valid) throw new Error("Unexpected fixture exchange");
}

export async function* frames(stream) {
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let bytes = 0;
  let count = 0;
  let pending = "";
  for await (const chunk of stream) {
    bytes += chunk.length;
    check(bytes <= 65536);
    const lines = (pending + decoder.decode(chunk, { stream: true })).split("\n");
    pending = lines.pop();
    for (const line of lines) {
      check(++count <= 128);
      let frame;
      try {
        frame = JSON.parse(line);
      } catch {
        throw new Error("Unexpected fixture exchange");
      }
      check(frame && typeof frame === "object" && !Array.isArray(frame));
      yield frame;
    }
  }
  check(!pending && !decoder.decode());
}

async function connection({ cwd, env, baseUrl }, name, challenge, resume) {
  const peer = fileURLToPath(new URL("./stdio-peer.mjs", import.meta.url));
  const child = spawn(process.execPath, [peer], {
    cwd, env: { ...env, FIXTURE_CASE: name, FIXTURE_URL: baseUrl },
    shell: false, windowsHide: true, stdio: ["pipe", "pipe", "ignore"],
    timeout: 5000, killSignal: "SIGKILL",
  });
  const closed = new Promise((resolve) => child.once("close", resolve));
  let failed = false;
  const fail = () => { failed = true; };
  child.on("error", fail);
  child.stdin.on("error", fail);
  try {
    const incoming = frames(child.stdout);
    const send = (frame) => child.stdin.write(JSON.stringify(frame) + "\n");
    async function request(id, method, params) {
      send({ id, method, params });
      const { value } = await incoming.next();
      check(value?.id === id && value.result && value.method === undefined && value.error === undefined);
      return value.result;
    }
    await request(0, "initialize", {
      clientInfo: { name: "terax_fixture", title: null, version: "1" }, capabilities: null,
    });
    send({ method: "initialized", params: {} });
    const result = resume
      ? await request(1, "thread/resume", { threadId: resume })
      : await request(1, "thread/start", {});
    const threadId = result.thread.id;
    check(!resume || threadId === resume);
    const trace = codexTrace(threadId, challenge);
    function write(frame) {
      trace.sent(frame);
      send(frame);
    }
    function start(id, text) {
      const part = { type: "text", text, text_elements: [] };
      write({ id, method: "turn/start", params: {
        threadId, input: name === "idle" ? [part, part] : [part],
        clientUserMessageId: resume ? "fresh" : text === challenge ? "delivery" : "warmup",
      } });
    }
    start(resume ? 3 : 2, name === "busy" ? "warmup" : challenge);
    let active;
    let done = false;
    let retried = false;
    for await (const frame of incoming) {
      check(!done);
      trace.received(frame);
      const { method, params, id } = frame;
      if (params && params.threadId !== threadId) continue;
      if (resume && active === undefined && method === undefined && id === 3) {
        active = frame.result.turn.id;
      } else if (!resume && method === "turn/started") {
        active = params.turn.id;
        if (name === "busy") start(3, challenge);
        if (name === "cancel") {
          write({ id: 3, method: "turn/interrupt", params: { threadId, turnId: active } });
        }
      } else if (method === "item/commandExecution/requestApproval") {
        check(name === "refused" && params.turnId === active);
        write({ id, result: { decision: "decline" } });
      } else if (method === "turn/completed" && params.turn.id === active) {
        if (name === "retry" && !retried) {
          retried = true;
          start(3, challenge);
        } else {
          done = true;
          child.stdin.end();
        }
      }
    }
    const code = await closed;
    check(!failed && (name === "lost" ? code === 23 && !done : code === 0 && done));
    return { threadId, report: trace.stop() };
  } finally {
    if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
    await closed;
  }
}

export async function stdioRun() {
  const cases = {};
  const http = {};
  try {
    for (const name of ["idle", "busy", "retry", "cancel", "refused", "lost"]) {
      const steps = ["challenge"];
      if (name !== "refused") steps.push(name === "cancel" ? "hold" : "receipt");
      if (name === "retry" || name === "lost") steps.push("receipt");
      const group = name === "lost" ? "lostAndReconnect" : name;
      http[group] = await withCodexFixture(steps, async (fixture) => {
        const challenge = await fixtureText(fixture.baseUrl, [], 1);
        const first = await connection(fixture, name, challenge);
        cases[name] = first.report;
        if (name === "lost") {
          const next = await connection(fixture, "reconnect", challenge, first.threadId);
          cases.reconnect = next.report;
        }
      });
      check(http[group].remaining === 0);
    }
    return { transport: "synthetic-stdio-v1", providerVersion: null, http, cases };
  } catch {
    throw new Error("Synthetic stdio run failed");
  }
}

if (isMain(import.meta)) {
  if (process.argv.length !== 3 || process.argv[2] !== "--synthetic-stdio") {
    process.exitCode = 2;
    console.error("Expected --synthetic-stdio");
  } else {
    try {
      console.log(JSON.stringify(await stdioRun()));
    } catch {
      process.exitCode = 1;
      console.error("Synthetic stdio run failed");
    }
  }
}
