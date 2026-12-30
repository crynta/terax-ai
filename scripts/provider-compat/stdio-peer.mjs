// Scripted Node peer. Only the delivery frame supplies the challenge.
import { isMain } from "./fixture.mjs";
import { fixtureText, post } from "./scenario.mjs";
import { frames } from "./stdio.mjs";

const { FIXTURE_CASE: name, FIXTURE_URL: url } = process.env;
const threadId = "fixture-thread";
const send = (frame) => process.stdout.write(JSON.stringify(frame) + "\n");
const reply = (id, result) => send({ id, result });
const notice = (method, params) => send({ method, params: { threadId, ...params } });
const turn = (id, status = "inProgress") => ({
  id, status, items: [], itemsView: "full", clientTurnId: null, rootTurnId: null,
  error: null, startedAt: null, completedAt: null, durationMs: null,
});
const started = (id) => notice("turn/started", { turn: turn(id) });
const end = (id, status) => notice("turn/completed", { turn: turn(id, status) });
function echo(turnId, clientId, content) {
  notice("item/started", {
    turnId, startedAtMs: 1, item: { type: "userMessage", id: "input", clientId, content },
  });
}
function commandItem(turnId) {
  notice("item/started", {
    turnId, startedAtMs: 2, item: { type: "commandExecution", id: "operation" },
  });
}
function receipt(turnId, text) {
  notice("item/completed", {
    turnId, completedAtMs: 2, item: {
      type: "agentMessage", id: "answer", phase: "final_answer", text,
      moderation: null, memoryCitation: null, delivery: null, questions: null,
    },
  });
}

async function serve() {
  const input = frames(process.stdin);
  async function expect(method) {
    const { value } = await input.next();
    if (!value || value.method !== method) throw new Error();
    return value;
  }
  reply((await expect("initialize")).id, { userAgent: "fixture" });
  await expect("initialized");
  const open = await expect(name === "reconnect" ? "thread/resume" : "thread/start");
  if (name === "reconnect" && open.params.threadId !== threadId) throw new Error();
  reply(open.id, { thread: { id: threadId } });

  if (name === "busy") {
    const warmup = await expect("turn/start");
    started("active");
    reply(warmup.id, { turn: turn("active") });
  }
  for (let attempt = 0; attempt < (name === "retry" ? 2 : 1); attempt++) {
    const { id, params } = await expect("turn/start");
    if (params.threadId !== threadId) throw new Error();
    const text = params.input[0].text;
    const turnId = name === "busy" ? "active" : "turn-" + id;
    const held = name === "cancel" ? await post(url, text) : null;
    if (name !== "busy") started(turnId);
    if (name === "reconnect") {
      // Replay old traffic while a new request for the same value is outstanding.
      reply(2, { turn: turn("turn-2") });
      started("turn-2");
      echo("turn-2", "delivery", params.input);
      commandItem("turn-2");
      receipt("turn-2", text);
      end("turn-2", "completed");
    }
    if (name !== "lost" && !(name === "retry" && !attempt)) {
      reply(id, { turn: turn(turnId) });
    }
    echo(turnId, params.clientUserMessageId, params.input);
    if (held) {
      const interrupt = await expect("turn/interrupt");
      if (interrupt.params.threadId !== threadId || interrupt.params.turnId !== turnId ||
          held.statusCode !== 200 || held.complete || held.destroyed) throw new Error();
      held.destroy();
      reply(interrupt.id, {});
      end(turnId, "interrupted");
    } else if (name === "refused") {
      send({ id: 8, method: "item/commandExecution/requestApproval", params: {
        kind: "command", threadId, turnId, itemId: "blocked", startedAtMs: 2, environmentId: null,
      } });
      const decision = await expect(undefined);
      if (decision.id !== 8 || decision.result.decision !== "decline") throw new Error();
      end(turnId, "failed");
    } else {
      commandItem(turnId);
      const index = name === "reconnect" ? 3 : 2 + attempt;
      const answer = await fixtureText(url, text, index);
      if (name === "lost") {
        process.exitCode = 23;
        await input.return();
        return;
      }
      receipt(turnId, answer);
      end(turnId, "completed");
    }
  }
  if (!(await input.next()).done) throw new Error();
}

if (isMain(import.meta)) {
  try {
    await serve();
  } catch {
    process.exitCode = 1;
    process.stdin.destroy();
  }
}
