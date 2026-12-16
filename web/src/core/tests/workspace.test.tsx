import { useTopic } from "@/core/state";
import { workspaceTopics } from "@/core/workspace";
import { render } from "@solidjs/testing-library";
import { createSignal, flush, onCleanup } from "solid-js";
import { expect, it, vi } from "vitest";

vi.mock("@/core/state", () => ({ useTopic: vi.fn() }));
vi.mock("@/core/commands", () => ({
  commands: { workspaceFlush: vi.fn(async () => {}) },
}));

it("keeps a single space subscription across focus changes and disposes it on unmount", () => {
  const [active, setActive] = createSignal("first");
  const subscribed = new Set<string>();
  vi.mocked(useTopic).mockImplementation((topic) => {
    subscribed.add(topic);
    onCleanup(() => {
      subscribed.delete(topic);
    });
    return topic === "workspace"
      ? {
          get value() {
            return { activeId: active() };
          },
        }
      : {};
  });
  const { unmount } = render(() => {
    const topics = workspaceTopics(true);
    return <output>{topics.space()?.activeTabId}</output>;
  });
  flush();
  expect([...subscribed]).toEqual(["workspace", "space:first"]);
  setActive("second");
  flush();
  expect([...subscribed]).toEqual(["workspace", "space:second"]);
  unmount();
  expect(subscribed.size).toBe(0);
});

it("subscribes to diff content only while the diff tab is active", () => {
  const [activeTabId, setActiveTabId] = createSignal(1);
  const subscribed = new Set<string>();
  vi.mocked(useTopic).mockImplementation((topic) => {
    subscribed.add(topic);
    onCleanup(() => subscribed.delete(topic));
    if (topic === "workspace") return { value: { activeId: "first" } };
    if (topic === "space:first") {
      return {
        get value() {
          return {
            activeTabId: activeTabId(),
            tabs: [
              { id: 1, kind: "editor" },
              { id: 2, kind: "ai-diff" },
            ],
          };
        },
      };
    }
    return {};
  });
  const { unmount } = render(() => {
    const model = workspaceTopics(true);
    return <output>{model.space()?.activeTabId}</output>;
  });
  flush();
  expect([...subscribed]).toEqual(["workspace", "space:first"]);
  setActiveTabId(2);
  flush();
  expect([...subscribed]).toEqual([
    "workspace",
    "space:first",
    "workspace-diff:2",
  ]);
  setActiveTabId(1);
  flush();
  expect([...subscribed]).toEqual(["workspace", "space:first"]);
  unmount();
  expect(subscribed.size).toBe(0);
});
