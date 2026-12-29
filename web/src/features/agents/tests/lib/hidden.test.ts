import type { OrchAgent_Serialize } from "@/core/commands";
import { arrange, type Sources } from "@/features/agents/lib/agentList";
import {
  type Hidden,
  isHidden,
  namesOf,
  put,
} from "@/features/agents/lib/hidden";
import { expect, it } from "vitest";

const HIDDEN = 1000;
const saved = (patch = {}) =>
  ({
    key: "claude:s",
    provider: "claude",
    sessionId: "s",
    name: "Old plan",
    projectRoot: "/work/app",
    presence: "saved",
    place: "unknown",
    lastActiveAt: 900,
    ...patch,
  }) as never;
const agent = (id: string, patch: Partial<OrchAgent_Serialize> = {}) =>
  ({
    id,
    kind: "claude",
    name: id,
    parent: null,
    projectRoot: "/work/app",
    cwd: "/work/app",
    native: { kind: "claude", sessionId: id, shortId: null },
    surface: { kind: "headless" },
    phase: "idle",
    observed: { kind: "live" },
    startedAt: 1,
    phaseSince: 900,
    lastResult: null,
    error: null,
    ...patch,
  }) as OrchAgent_Serialize;
const from = (rest: Partial<Sources>): Sources => ({
  agents: {},
  terminals: {},
  ...rest,
});
const hiddenIn = (all: Sources, hidden: Hidden) =>
  arrange(all)
    .filter((node) => isHidden(node, all, hidden))
    .map(({ key }) => key);

it("keeps a quiet session away and brings back one that went on", () => {
  const at = { "claude:s": HIDDEN };
  const list = (patch = {}) =>
    hiddenIn(from({ found: { "claude:s": saved(patch) } }), at);
  expect(list()).toEqual(["claude:s"]);
  expect(list({ lastActiveAt: 1001 })).toEqual([]);
  expect(list({ presence: "working" })).toEqual([]);
  expect(list({ presence: "waiting" })).toEqual([]);
});

it("knows a session by the ids it had before", () => {
  const found = { "claude:s": saved({ joined: ["claude:copy"] }) };
  expect(hiddenIn(from({ found }), { "claude:copy": HIDDEN })).toEqual([
    "claude:s",
  ]);
});

it("moves a lead with its workers, and back when one of them needs somebody", () => {
  const at = { "claude:boss": HIDDEN };
  const list = (worker: Partial<OrchAgent_Serialize>, lead = {}) =>
    hiddenIn(
      from({
        agents: {
          boss: agent("boss", lead),
          kid: agent("kid", { parent: "boss", ...worker }),
        },
      }),
      at,
    );
  expect(list({})).toEqual(["boss"]);
  expect(list({ phase: "needsApproval" })).toEqual([]);
  expect(list({ phase: "working" })).toEqual([]);
  expect(list({ phaseSince: 1001 })).toEqual([]);
  // Quitting Terax ends sessions, which is nothing they did.
  const quit = { phase: "stopped" as const, phaseSince: 5000 };
  expect(list(quit, quit)).toEqual(["boss"]);
  // A worker is never put away on its own.
  expect(list({}, { native: null })).toEqual([]);
});

it("hides by session and never by a pane that gets reused", () => {
  const terminals = {
    5: {
      ptyId: 5,
      tabId: 5,
      leafId: 5,
      session: { agent: "claude", state: "idle", stateSince: 1, subagents: {} },
    },
  } as never;
  expect(namesOf("5", from({ terminals }))).toEqual([]);
  const all = from({ found: { "claude:s": saved({ lastActiveAt: 9e15 }) } });
  const [node] = arrange(all);
  const next = put(node, all, { "codex:x": 1 }, true);
  // Also when its clock is ahead of this one.
  expect(next).toEqual({ "codex:x": 1, "claude:s": 9e15 });
  expect(put(node, all, next, false)).toEqual({ "codex:x": 1 });
});
