import type { AgentEntity_Serialize, Tab_Serialize } from "@/core/commands";
import { createRoot, createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { reviewDoor } from "../door";
import { closeReview, openReview, reviewTarget } from "../open";

afterEach(() => {
  closeReview();
  flush();
});

const tab = (id: number, kind = "terminal") => ({ id, kind }) as Tab_Serialize;
const entity = (ptyId: number, state: string) =>
  ({ ptyId, session: { agent: "claude", state } }) as AgentEntity_Serialize;

function setup() {
  const [active, setActive] = createSignal(tab(1));
  const [folder, setFolder] = createSignal<string | null>("/a");
  const [agents, setAgents] = createSignal<
    Record<string, AgentEntity_Serialize>
  >({});
  const pasteText = vi.fn(() => true);
  const [door, dispose] = createRoot((dispose) => [
    reviewDoor({
      folder,
      tab: active,
      pane: () => ({ ptyId: 7, pasteText }),
      agents,
    }),
    dispose,
  ]);
  flush();
  return { door, dispose, setActive, setFolder, setAgents, pasteText };
}

it("follows when an agent works in the terminal on screen", () => {
  const { door, dispose, setAgents } = setup();
  door.open();
  flush();
  expect(reviewTarget()).toMatchObject({ folder: "/a", follow: false });
  setAgents({ 7: entity(7, "working") });
  flush();
  door.open();
  flush();
  expect(reviewTarget()?.follow).toBe(true);
  dispose();
});

it("goes with the terminal, but stays while a file is on screen", () => {
  const { door, dispose, setActive, setFolder } = setup();
  door.open();
  setActive(tab(2, "editor"));
  setFolder("/b");
  flush();
  expect(reviewTarget()?.folder).toBe("/a");
  setActive(tab(3));
  flush();
  expect(reviewTarget()).toMatchObject({ folder: "/b", focus: false });
  dispose();
});

it("keeps a worker's checkout until another terminal comes to the front", () => {
  const { dispose, setActive, setFolder } = setup();
  openReview({ folder: "/worker", agent: { key: "w", name: "Run tests" } });
  setFolder("/a/src");
  flush();
  expect(reviewTarget()?.folder).toBe("/worker");
  setActive(tab(2));
  flush();
  expect(reviewTarget()).toMatchObject({ folder: "/a/src" });
  expect(reviewTarget()?.agent).toBeUndefined();
  dispose();
});

it("offers the agent of the terminal, and says when it asks something", () => {
  const { door, dispose, setAgents } = setup();
  expect(door.agent()).toBeUndefined();
  setAgents({ 7: entity(7, "needs-approval") });
  flush();
  expect(door.agent()).toMatchObject({ name: "Claude", asking: true });
  setAgents({ 7: entity(7, "exited") });
  flush();
  expect(door.agent()).toBeUndefined();
  dispose();
});

it("keeps a pull request open when another terminal comes on screen", () => {
  const { dispose, setActive, setFolder } = setup();
  const item = {
    repo: { host: "github.com", owner: "ada", name: "harbor" },
    number: 7,
  };
  openReview({ folder: "/a", item });
  flush();
  setActive(tab(3));
  setFolder("/b");
  flush();
  expect(reviewTarget()).toMatchObject({ folder: "/b", item });
  dispose();
});
