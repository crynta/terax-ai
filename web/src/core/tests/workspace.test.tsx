import { render } from "@solidjs/testing-library";
import { useTopic } from "@/core/state";
import { workspaceTopics } from "@/core/workspace";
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
