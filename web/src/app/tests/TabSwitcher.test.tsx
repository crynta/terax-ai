import { createTabSwitcher, TabSwitcherHud } from "@/app/TabSwitcher";
import type { SpaceView_Serialize, Tab_Serialize } from "@/core/commands";
import { cleanup, render } from "@solidjs/testing-library";
import { createRoot, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

function terminal(id: number): Tab_Serialize {
  return {
    kind: "terminal",
    id,
    title: `Terminal ${id}`,
    cold: false,
    tree: { kind: "leaf", id: id * 10, slotId: null, cwd: null },
    activeLeafId: id * 10,
    cwd: null,
    blocks: false,
    private: false,
    customTitle: null,
  };
}

const view: SpaceView_Serialize = {
  tabs: [terminal(1), terminal(2), terminal(3)],
  activeTabId: 1,
  tabMru: [1, 2, 3],
};

afterEach(() => cleanup());

it("keeps the selected tab in view while stepping", () => {
  let controller!: ReturnType<typeof createTabSwitcher>;
  const dispose = createRoot((dispose) => {
    controller = createTabSwitcher(() => view, vi.fn());
    return dispose;
  });
  const ui = render(() => (
    <TabSwitcherHud view={view} controller={controller} />
  ));
  controller.step(1);
  flush();

  const rows = Array.from(
    ui.container.querySelectorAll<HTMLElement>("[data-tab-switcher-id]"),
  );
  expect(rows.map((row) => row.dataset.tabSwitcherId)).toEqual(["1", "2", "3"]);
  const scrolled = rows.map((row) => {
    const scrollIntoView = vi.fn();
    row.scrollIntoView = scrollIntoView;
    return scrollIntoView;
  });

  controller.step(1);
  flush();
  expect(scrolled[2]).toHaveBeenCalledExactlyOnceWith({ block: "nearest" });
  expect(scrolled[0]).not.toHaveBeenCalled();
  expect(scrolled[1]).not.toHaveBeenCalled();

  controller.step(1);
  flush();
  expect(scrolled[0]).toHaveBeenCalledExactlyOnceWith({ block: "nearest" });

  dispose();
});
