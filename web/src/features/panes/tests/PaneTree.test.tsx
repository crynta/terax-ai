import { commands, type PaneNode, type Tab } from "@/core/commands";
import { capturePaneBounds, PaneTree } from "@/features/panes/PaneTree";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("@/core/commands", () => ({
  commands: { workspacePane: vi.fn().mockResolvedValue(null) },
}));

function focusRequest(index = 0) {
  const action = vi.mocked(commands.workspacePane).mock.calls[index][1];
  if (action.kind !== "focus" || !action.requestId)
    throw new Error("Missing focus request");
  return action.requestId;
}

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

function expectFocusRequests(...leafIds: number[]) {
  expect(vi.mocked(commands.workspacePane).mock.calls).toEqual(
    leafIds.map((leafId) => [
      terminal.id,
      { kind: "focus", leafId, requestId: expect.any(Number) },
    ]),
  );
}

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
    requestId: expect.any(Number),
  });
  expect(second.getAttribute("data-pane-focused")).toBeNull();

  setTab({ ...terminal, activeLeafId: 2, lastFocusRequest: focusRequest() });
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

it("keeps a maximized terminal through metadata, ratio and visibility updates", () => {
  const [tab, setTab] = createSignal<Tab>(terminal);
  const [visible, setVisible] = createSignal(true);
  const changed = vi.fn();
  const ui = render(() => (
    <PaneTree
      tab={tab()}
      visible={visible()}
      onVisibleLeavesChanged={changed}
    />
  ));
  fireEvent.click(ui.getAllByRole("button", { name: "Maximize pane" })[0]);
  flush();
  const restore = ui.getByRole("button", { name: "Restore panes" });
  expect(changed).toHaveBeenLastCalledWith(terminal.id, [left.id]);

  setTab({
    ...terminal,
    title: "build",
    cwd: "/tmp",
    tree: { ...split, ratios: [0.3, 0.7] },
  });
  flush();
  expect(ui.queryByRole("button", { name: "Restore panes" })).toBe(restore);
  expect(changed).toHaveBeenLastCalledWith(terminal.id, [left.id]);

  setVisible(false);
  flush();
  expect(changed).toHaveBeenLastCalledWith(terminal.id, []);
  setTab({ ...terminal, title: "ready" });
  flush();
  setVisible(true);
  flush();
  expect(changed).toHaveBeenLastCalledWith(terminal.id, [left.id]);
  expect(commands.workspacePane).not.toHaveBeenCalled();
  fireEvent.click(restore);
  flush();
  expect(changed).toHaveBeenLastCalledWith(terminal.id, [left.id, right.id]);
});

it("drops the old maximization when the root split collapses and is recreated", () => {
  const [tab, setTab] = createSignal<Tab>(terminal);
  const ui = render(() => <PaneTree tab={tab()} />);
  fireEvent.click(ui.getAllByRole("button", { name: "Maximize pane" })[0]);
  flush();
  setTab({ ...terminal, tree: left });
  flush();
  setTab({ ...terminal, tree: { ...split, id: 8 } });
  flush();
  expect(ui.queryByRole("button", { name: "Restore panes" })).toBeNull();
  expect(ui.getAllByRole("button", { name: "Maximize pane" })).toHaveLength(2);
});

it("waits for the new active leaf when maximizing an unfocused pane", () => {
  const [tab, setTab] = createSignal<Tab>(terminal);
  const changed = vi.fn();
  const ui = render(() => (
    <PaneTree tab={tab()} onVisibleLeavesChanged={changed} />
  ));
  fireEvent.click(ui.getAllByRole("button", { name: "Maximize pane" })[1]);
  flush();
  expect(commands.workspacePane).toHaveBeenCalledExactlyOnceWith(terminal.id, {
    kind: "focus",
    leafId: right.id,
    requestId: expect.any(Number),
  });
  setTab({
    ...terminal,
    activeLeafId: right.id,
    lastFocusRequest: focusRequest(),
  });
  flush();
  expect(changed).toHaveBeenLastCalledWith(terminal.id, [right.id]);
  setTab({
    ...terminal,
    activeLeafId: right.id,
    lastFocusRequest: focusRequest(),
    title: "updated",
  });
  flush();
  expect(changed).toHaveBeenLastCalledWith(terminal.id, [right.id]);
});

it("does not revive a rejected maximize when that pane is focused later", async () => {
  const [tab, setTab] = createSignal<Tab>(terminal);
  const onError = vi.fn();
  vi.mocked(commands.workspacePane).mockRejectedValueOnce(
    new Error("Cannot focus"),
  );
  const ui = render(() => <PaneTree tab={tab()} onError={onError} />);
  fireEvent.click(ui.getAllByRole("button", { name: "Maximize pane" })[1]);
  await vi.waitFor(() => expect(onError).toHaveBeenCalledOnce());
  setTab({ ...terminal, activeLeafId: right.id });
  flush();
  expect(ui.queryByRole("button", { name: "Restore panes" })).toBeNull();
});

it("retains a newer maximize while an earlier focus update is delivered", () => {
  const third = { kind: "leaf", id: 4 } as const;
  const tree = {
    ...split,
    children: [left, right, third],
    ratios: [0.3, 0.3, 0.4],
  };
  const [tab, setTab] = createSignal<Tab>({ ...terminal, tree });
  const changed = vi.fn();
  const ui = render(() => (
    <PaneTree tab={tab()} onVisibleLeavesChanged={changed} />
  ));
  const buttons = ui.getAllByRole("button", { name: "Maximize pane" });
  fireEvent.click(buttons[1]);
  flush();
  fireEvent.click(buttons[2]);
  flush();
  setTab({
    ...terminal,
    tree,
    activeLeafId: right.id,
    lastFocusRequest: focusRequest(),
  });
  flush();
  setTab({
    ...terminal,
    tree,
    activeLeafId: third.id,
    lastFocusRequest: focusRequest(1),
  });
  flush();
  expect(changed).toHaveBeenLastCalledWith(terminal.id, [third.id]);
  expectFocusRequests(right.id, third.id);
});

it.each(["close", "switch", "unmount"] as const)(
  "ignores a stale focus failure after %s",
  async (change) => {
    const third = { kind: "leaf", id: 4 } as const;
    const [tab, setTab] = createSignal<Tab>(terminal);
    const [visible, setVisible] = createSignal(true);
    const onError = vi.fn();
    let reject!: (error: Error) => void;
    const request = new Promise<never>((_, fail) => {
      reject = fail;
    });
    vi.mocked(commands.workspacePane).mockReturnValueOnce(request);
    const ui = render(() => (
      <PaneTree tab={tab()} visible={visible()} onError={onError} />
    ));
    const panes = () =>
      ui.container.querySelectorAll<HTMLElement>("[data-pane-leaf]");
    fireEvent.click(ui.getAllByRole("button", { name: "Maximize pane" })[1]);
    flush();
    if (change === "unmount") ui.unmount();
    else if (change === "close") {
      setVisible(false);
      setTab({ ...terminal, tree: { ...split, children: [left, third] } });
      flush();
      setVisible(true);
      flush();
      fireEvent.mouseDown(panes()[0]);
      expect(commands.workspacePane).toHaveBeenCalledOnce();
    } else {
      fireEvent.mouseDown(panes()[0]);
      expect(commands.workspacePane).toHaveBeenCalledTimes(2);
    }
    reject(new Error("Pane disappeared"));
    await expect(request).rejects.toThrow("Pane disappeared");
    flush();
    expect(onError).not.toHaveBeenCalled();
    if (change === "switch") {
      setTab({ ...terminal, activeLeafId: right.id });
      flush();
    }
    expect(ui.queryByRole("button", { name: "Restore panes" })).toBeNull();
  },
);

it.each([false, true])(
  "keeps the last keyboard target through a stale focus update (maximized: %s)",
  (maximize) => {
    const [tab, setTab] = createSignal<Tab>(terminal);
    const ui = render(() => <PaneTree tab={tab()} />);
    const [first, second] = ui.getAllByRole("button", {
      name: "Maximize pane",
    });
    second.focus();
    first.focus();
    if (maximize) fireEvent.click(first);
    flush();
    for (const [i, id] of [right.id, left.id].entries()) {
      setTab({
        ...terminal,
        activeLeafId: id,
        lastFocusRequest: focusRequest(i),
      });
      flush();
      expect(document.activeElement).toBe(first);
      if (maximize)
        expect(ui.getByRole("button", { name: "Restore panes" })).toBe(first);
    }
    expectFocusRequests(right.id, left.id);
  },
);

it.each(["before", "after"] as const)(
  "keeps the original pane maximized when success arrives %s an older snapshot",
  async (order) => {
    const [tab, setTab] = createSignal<Tab>(terminal);
    let finish!: () => void;
    const reply = new Promise<null>((resolve) => {
      finish = () => resolve(null);
    });
    const pane = vi.mocked(commands.workspacePane);
    pane.mockResolvedValueOnce(null).mockReturnValueOnce(reply);
    const ui = render(() => <PaneTree tab={tab()} />);
    const [first, second] = ui.getAllByRole("button", {
      name: "Maximize pane",
    });
    second.focus();
    first.focus();
    fireEvent.click(first);
    flush();
    expect(focusRequest(1)).toBeGreaterThan(focusRequest());
    const older = () => {
      setTab({
        ...terminal,
        activeLeafId: right.id,
        lastFocusRequest: focusRequest(),
      });
      flush();
    };
    if (order === "after") older();
    finish();
    await reply;
    await Promise.resolve();
    flush();
    if (order === "before") older();
    expect(ui.getByRole("button", { name: "Restore panes" })).toBe(first);
    expect(document.activeElement).toBe(first);
    setTab({ ...terminal, lastFocusRequest: focusRequest(1) });
    flush();
    expect(ui.getByRole("button", { name: "Restore panes" })).toBe(first);
    expect(pane).toHaveBeenCalledTimes(2);
  },
);

it("releases a maximize when a single snapshot contains both the request and a later cycle", () => {
  const prior = 5000;
  const [tab, setTab] = createSignal<Tab>({
    ...terminal,
    lastFocusRequest: prior,
  });
  const ui = render(() => <PaneTree tab={tab()} />);
  fireEvent.click(ui.getAllByRole("button", { name: "Maximize pane" })[1]);
  const request = focusRequest();
  expect(request).toBeGreaterThan(prior);
  setTab({ ...terminal, lastFocusRequest: request });
  flush();
  setTab({ ...terminal, activeLeafId: right.id, lastFocusRequest: request });
  flush();
  expect(ui.queryByRole("button", { name: "Restore panes" })).toBeNull();
  expect(document.activeElement).toBe(
    ui.container.querySelector('[data-pane-leaf="2"]'),
  );
  expectFocusRequests(right.id);
});

it("follows a workspace cycle received before the maximize reply", async () => {
  const [tab, setTab] = createSignal<Tab>(terminal);
  let finish!: () => void;
  vi.mocked(commands.workspacePane).mockReturnValueOnce(
    new Promise((resolve) => {
      finish = () => resolve(null);
    }),
  );
  const ui = render(() => <PaneTree tab={tab()} />);
  const [first, second] = ui.getAllByRole("button", { name: "Maximize pane" });
  fireEvent.click(second);
  const setActive = (id: number) =>
    setTab({ ...terminal, activeLeafId: id, lastFocusRequest: focusRequest() });
  setActive(right.id);
  flush();
  expect(ui.getByRole("button", { name: "Restore panes" })).toBe(second);
  setActive(left.id);
  flush();
  finish();
  await vi.waitFor(() => {
    expect(document.activeElement).toBe(first.closest("[data-pane-leaf]"));
    expect(ui.queryByRole("button", { name: "Restore panes" })).toBeNull();
  });
  setActive(right.id);
  flush();
  expect(ui.queryByRole("button", { name: "Restore panes" })).toBeNull();
  expect(commands.workspacePane).toHaveBeenCalledOnce();
});

it("applies the workspace focus if the last keyboard move fails", async () => {
  const [active, setActive] = createSignal(1);
  const onError = vi.fn();
  const ui = render(() => (
    <PaneTree tab={{ ...terminal, activeLeafId: active() }} onError={onError} />
  ));
  const [first, second] = ui.getAllByRole("button", { name: "Maximize pane" });
  second.focus();
  vi.mocked(commands.workspacePane).mockRejectedValueOnce(
    new Error("Cannot switch back"),
  );
  first.focus();
  setActive(right.id);
  flush();
  expect(document.activeElement).toBe(first);
  await vi.waitFor(() => {
    expect(onError).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(second.closest("[data-pane-leaf]"));
  });
  expect(commands.workspacePane).toHaveBeenCalledTimes(2);
});

it("allows a pointer to change the requested focus back before a reply", () => {
  const ui = render(() => <PaneTree tab={terminal} />);
  const [first, second] =
    ui.container.querySelectorAll<HTMLElement>("[data-pane-leaf]");
  second.focus();
  fireEvent.mouseDown(first);
  expectFocusRequests(right.id, left.id);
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
