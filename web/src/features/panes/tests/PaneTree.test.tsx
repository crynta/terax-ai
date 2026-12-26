import { commands, type PaneNode, type Tab } from "@/core/commands";
import { capturePaneBounds, PaneTree } from "@/features/panes/PaneTree";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("@/core/commands", () => ({
  commands: { workspacePane: vi.fn().mockResolvedValue(null) },
}));

const left = { kind: "leaf", id: 1 } as const;
const right = { kind: "leaf", id: 2 } as const;
const split: PaneNode = {
  kind: "split",
  id: 3,
  dir: "row",
  children: [left, right],
  ratios: [0.6, 0.4],
};
const terminal: Tab = {
  id: 20,
  title: "Terminal",
  cold: false,
  kind: "terminal",
  tree: split,
  activeLeafId: 1,
  blocks: false,
  private: false,
};

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1000);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(1000);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});

it("renders topic splits and moves focus via typed commands and topic updates", () => {
  const [tab, setTab] = createSignal<Tab>({ ...terminal, tree: left });
  const { container, getAllByText } = render(() => <PaneTree tab={tab()} />);
  expect(getAllByText("Terminal")).toHaveLength(1);
  expect(container.querySelector("[data-pane-split]")).toBeNull();
  expect(document.activeElement).toBe(
    container.querySelector('[data-pane-leaf="1"]'),
  );
  setTab(terminal);
  flush();
  expect(getAllByText("Terminal")).toHaveLength(2);
  const surfaces = () =>
    container.querySelectorAll("[data-pane-split] [data-pane-leaf]");
  const leaves = surfaces();
  expect(leaves).toHaveLength(2);
  expect(document.activeElement).toBe(
    container.querySelector('[data-pane-leaf="1"]'),
  );
  const second = container.querySelector<HTMLElement>('[data-pane-leaf="2"]');
  if (!second) throw new Error("Expected the right leaf");
  fireEvent.mouseDown(second);
  expect(commands.workspacePane).toHaveBeenCalledExactlyOnceWith(20, {
    kind: "focus",
    leafId: 2,
  });
  expect(second.getAttribute("data-pane-focused")).toBeNull();

  setTab({ ...terminal, activeLeafId: 2 });
  flush();
  expect(surfaces()[0]).toBe(leaves[0]);
  expect(surfaces()[1]).toBe(second);
  expect(leaves[0].hasAttribute("data-pane-focused")).toBe(false);
  expect(second.getAttribute("data-pane-focused")).toBe("true");
  expect(document.activeElement).toBe(second);
});

it("reports visible leaves without tracking the active tab read by the host", () => {
  const [active, setActive] = createSignal(terminal.id);
  const [sibling, setSibling] = createSignal<Tab>({
    ...terminal,
    id: 21,
    tree: right,
    activeLeafId: 2,
  });
  const seen = vi.fn();
  const warn = vi.spyOn(console, "warn");
  function report(id: number, leaves: readonly number[]) {
    if (id === active()) seen(id, leaves);
  }
  render(() => (
    <>
      <PaneTree
        tab={terminal}
        visible={terminal.id === active()}
        onVisibleLeavesChanged={report}
      />
      <PaneTree
        tab={sibling()}
        visible={sibling().id === active()}
        onVisibleLeavesChanged={report}
      />
    </>
  ));
  expect(seen).toHaveBeenCalledExactlyOnceWith(20, [1, 2]);
  setSibling({ ...terminal, id: 21 });
  flush();
  expect(seen).toHaveBeenCalledOnce();
  setActive(21);
  flush();
  expect(seen).toHaveBeenLastCalledWith(21, [1, 2]);
  setActive(20);
  flush();
  expect(seen.mock.calls).toEqual([
    [20, [1, 2]],
    [21, [1, 2]],
    [20, [1, 2]],
  ]);
  expect(warn.mock.calls.flat().map(String).join(" ")).not.toMatch(
    /STRICT_READ_UNTRACKED|untracked reactive read/i,
  );
});

it("uses persisted split ratios, commits keyboard changes, and responds to replacements", async () => {
  const [tab, setTab] = createSignal<Tab>(terminal);
  const { getByRole } = render(() => <PaneTree tab={tab()} />);
  await Promise.resolve();
  flush();
  const divider = getByRole("separator");
  expect(divider.getAttribute("aria-orientation")).toBe("vertical");
  expect(divider.getAttribute("aria-valuenow")).toBe("60");
  expect(commands.workspacePane).not.toHaveBeenCalled();
  fireEvent.keyDown(divider, { key: "ArrowRight" });
  expect(commands.workspacePane).toHaveBeenCalledExactlyOnceWith(20, {
    kind: "resize",
    splitId: 3,
    ratios: [0.65, 0.35],
  });

  setTab({ ...terminal, tree: { ...split, dir: "col", ratios: [0.3, 0.7] } });
  flush();
  expect(divider.getAttribute("aria-orientation")).toBe("horizontal");
  expect(divider.getAttribute("aria-valuenow")).toBe("30");
  expect(commands.workspacePane).toHaveBeenCalledOnce();
});

it("excludes the gutter from drag ratios and commits only the original pointer", async () => {
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1005);
  const { getByRole } = render(() => <PaneTree tab={terminal} />);
  const divider = getByRole("separator");
  vi.spyOn(divider, "offsetWidth", "get").mockReturnValue(5);
  await Promise.resolve();
  flush();

  fireEvent.pointerDown(divider, { button: 0, clientX: 600, pointerId: 1 });
  fireEvent.pointerDown(divider, { button: 0, clientX: 600, pointerId: 2 });
  fireEvent.pointerMove(window, { clientX: 700, pointerId: 1 });
  fireEvent.pointerMove(window, { clientX: 800, pointerId: 2 });
  fireEvent.pointerUp(window, { pointerId: 2 });
  flush();
  expect(divider.getAttribute("aria-valuenow")).toBe("70");
  expect(commands.workspacePane).not.toHaveBeenCalled();
  fireEvent.pointerUp(window, { pointerId: 1 });
  flush();
  expect(commands.workspacePane).toHaveBeenCalledExactlyOnceWith(20, {
    kind: "resize",
    splitId: 3,
    ratios: [0.7, 0.3],
  });
});

it("maximizes and restores while retaining split content and passing live renderer props", async () => {
  const renderer = vi.fn(
    (props: { visible: boolean; leaf: { id: number } }) => (
      <span data-id={props.leaf.id}>
        {props.visible ? "Visible" : "Hidden"}
      </span>
    ),
  );
  const { getAllByRole, getByRole, getAllByText, getByText } = render(() => (
    <PaneTree tab={terminal} registry={{ terminal: renderer }} />
  ));
  await Promise.resolve();
  const toggle = getAllByRole("button", { name: "Maximize pane" })[0];
  fireEvent.click(toggle);
  flush();
  expect(getByText("Visible").getAttribute("data-id")).toBe("1");
  expect(getByText("Visible").closest("[data-pane-split]")).toBeNull();
  expect(getByText("Hidden").getAttribute("data-id")).toBe("2");
  expect(renderer).toHaveBeenCalledTimes(2);
  const restore = getByRole("button", { name: "Restore panes" });
  fireEvent.click(restore);
  flush();
  expect(getAllByText("Visible")).toHaveLength(2);
  expect(toggle.closest("[data-pane-split]")).toBeTruthy();
  expect(renderer).toHaveBeenCalledTimes(2);
  expect(commands.workspacePane).not.toHaveBeenCalled();
});

it("renders nonterminal tabs through the same typed registry", () => {
  const { getByText, queryByRole } = render(() => (
    <PaneTree
      tab={{
        kind: "editor",
        id: 21,
        title: "File",
        path: "/repo/notes.md",
        dirty: false,
        preview: false,
        cold: false,
      }}
      registry={{ editor: (props) => <span>{props.tab.path}</span> }}
    />
  ));
  expect(getByText("/repo/notes.md")).toBeTruthy();
  expect(queryByRole("separator")).toBeNull();
});

it("clears maximization when the active leaf changes in a hidden tab", () => {
  const [visible, setVisible] = createSignal(true);
  const [activeLeafId, setActiveLeafId] = createSignal(terminal.activeLeafId);
  const { getAllByRole, getByRole, queryByRole } = render(() => (
    <PaneTree
      tab={{ ...terminal, activeLeafId: activeLeafId() }}
      visible={visible()}
    />
  ));
  fireEvent.click(getAllByRole("button", { name: "Maximize pane" })[0]);
  flush();
  expect(getByRole("button", { name: "Restore panes" })).toBeTruthy();

  setVisible(false);
  flush();
  setActiveLeafId(2);
  flush();
  setActiveLeafId(1);
  setVisible(true);
  flush();
  expect(queryByRole("button", { name: "Restore panes" })).toBeNull();
});

it("allows a double-click on placeholder content to maximize the pane", () => {
  const { getAllByText, getByRole } = render(() => <PaneTree tab={terminal} />);
  fireEvent.dblClick(getAllByText("Terminal")[0]);
  flush();
  expect(getByRole("button", { name: "Restore panes" })).toBeTruthy();
});

it("captures finite live geometry only for visible leaves", () => {
  const { container } = render(() => <PaneTree tab={terminal} />);
  const visible = container.querySelector<HTMLElement>('[data-pane-leaf="1"]');
  if (!visible) throw new Error("Expected the left leaf");
  vi.spyOn(visible, "getBoundingClientRect").mockReturnValue(
    new DOMRect(4, 5, 10, 20),
  );
  expect(capturePaneBounds(container)).toEqual([
    { id: 1, left: 4, top: 5, right: 14, bottom: 25 },
  ]);
});

it("reapplies topic ratios after a resize rejection", async () => {
  const error = new Error("Split no longer exists");
  vi.mocked(commands.workspacePane).mockRejectedValueOnce(error);
  const onError = vi.fn();
  const { getByRole } = render(() => (
    <PaneTree tab={terminal} onError={onError} />
  ));
  await Promise.resolve();
  flush();
  const divider = getByRole("separator");
  fireEvent.keyDown(divider, { key: "ArrowRight" });
  flush();
  expect(divider.getAttribute("aria-valuenow")).toBe("65");
  await vi.waitFor(() => {
    expect(onError).toHaveBeenCalledExactlyOnceWith(error);
    expect(divider.getAttribute("aria-valuenow")).toBe("60");
  });
});

it("preserves distinct nested separator controls for the same root slot", async () => {
  const { getAllByRole } = render(() => (
    <PaneTree
      tab={{
        ...terminal,
        tree: {
          ...split,
          children: [
            {
              ...split,
              id: 4,
              dir: "col",
              children: [left, { kind: "leaf", id: 5 }],
            },
            right,
          ],
        },
      }}
    />
  ));
  await Promise.resolve();
  flush();
  const controls = getAllByRole("separator").map((divider) =>
    divider.getAttribute("aria-controls"),
  );
  expect(controls).toEqual([
    "pane-20-split-4-slot-1",
    "pane-20-split-3-slot-1",
  ]);
});
