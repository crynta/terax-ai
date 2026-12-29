import { markTabs } from "@/core/attention";
import { commands, type Tab_Serialize } from "@/core/commands";
import { TabBar } from "@/features/tabs/TabBar";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, describe, expect, it, onTestFinished, vi } from "vitest";

vi.mock("@/core/commands", () => ({
  commands: { workspaceCommand: vi.fn().mockResolvedValue(null) },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

function terminal(
  id: number,
  title: string,
): Extract<Tab_Serialize, { kind: "terminal" }> {
  return {
    id,
    title,
    kind: "terminal",
    cold: false,
    blocks: false,
    private: false,
    activeLeafId: id,
    tree: { kind: "leaf", id, slotId: id, cwd: null },
    cwd: null,
    customTitle: null,
  };
}

it("dispatches selection, rename, pin and close while rendering authoritative updates", async () => {
  const [tabs, setTabs] = createSignal<Tab_Serialize[]>([
    terminal(1, "Shell"),
    {
      id: 2,
      title: "file.ts",
      cold: false,
      kind: "editor",
      path: "/file.ts",
      dirty: true,
      preview: true,
      overrideLanguage: null,
    },
  ]);
  const [active, setActive] = createSignal(1);
  const onClose = vi.fn();
  const ui = render(() => (
    <TabBar
      tabs={tabs()}
      activeId={active()}
      spaces={[]}
      spaceId="a"
      onClose={onClose}
    />
  ));
  flush();
  const editor = ui.getByRole("tab", { name: /file.ts/ });
  fireEvent.click(editor);
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "focusTab",
    tabId: 2,
  });
  expect(editor.getAttribute("aria-selected")).toBe("false");
  setActive(2);
  flush();
  expect(editor.getAttribute("aria-selected")).toBe("true");
  fireEvent.click(ui.getByRole("button", { name: "Editor language" }));
  flush();
  fireEvent.click(
    await screen.findByRole("menuitemradio", { name: /Auto Detect/ }),
  );
  flush();
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "setOverrideLanguage",
    tabId: 2,
    language: null,
  });
  fireEvent.click(ui.getByRole("button", { name: "Editor language" }));
  flush();
  expect(screen.queryByRole("menuitemradio", { name: "Luau" })).toBeNull();
  fireEvent.click(
    await screen.findByRole("menuitem", { name: /All languages/ }),
  );
  flush();
  fireEvent.click(await screen.findByRole("menuitemradio", { name: "Luau" }));
  flush();
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "setOverrideLanguage",
    tabId: 2,
    language: "luau",
  });
  fireEvent.dblClick(editor);
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "pinTab",
    tabId: 2,
  });

  fireEvent.contextMenu(ui.getByRole("tab", { name: "Shell" }));
  flush();
  fireEvent.click(await screen.findByRole("menuitem", { name: "Rename" }));
  flush();
  const input = ui.getByRole("textbox", {
    name: "Rename tab",
  }) as HTMLInputElement;
  input.value = "Build";
  fireEvent.keyDown(input, { key: "Enter" });
  flush();
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "renameTab",
    tabId: 1,
    title: "Build",
  });
  expect(ui.getByRole("tab", { name: "Shell" })).toBeDefined();
  setTabs(([first, second]) => [{ ...first, title: "Build" }, second]);
  flush();
  expect(ui.getByRole("tab", { name: "Build" })).toBeDefined();
  fireEvent.click(ui.getAllByRole("button", { name: "Close tab" })[0]);
  expect(onClose).toHaveBeenCalledExactlyOnceWith({ kind: "tab", tabId: 1 });
});

it("closes a background tab on middle press without activating it or closing twice", () => {
  const onClose = vi.fn();
  const ui = render(() => (
    <TabBar
      tabs={[terminal(1, "One"), terminal(2, "Two")]}
      activeId={1}
      spaces={[]}
      spaceId="a"
      onClose={onClose}
    />
  ));
  const tab = ui.getByRole("tab", { name: "Two" });
  fireEvent.mouseDown(tab, { button: 0 });
  fireEvent.mouseDown(tab, { button: 2 });
  expect(onClose).not.toHaveBeenCalled();

  fireEvent.pointerDown(tab, { button: 1, pointerId: 1 });
  expect(fireEvent.mouseDown(tab, { button: 1 })).toBe(false);
  expect(onClose).toHaveBeenCalledExactlyOnceWith({ kind: "tab", tabId: 2 });
  fireEvent.pointerUp(tab, { button: 1, pointerId: 1 });
  fireEvent(tab, new MouseEvent("auxclick", { bubbles: true, button: 1 }));
  expect(onClose).toHaveBeenCalledOnce();
  expect(commands.workspaceCommand).not.toHaveBeenCalled();
});

it("uses the same last-tab rule for middle press and the close button", () => {
  const [tabs, setTabs] = createSignal<Tab_Serialize[]>([terminal(1, "One")]);
  const onClose = vi.fn();
  const ui = render(() => (
    <TabBar
      tabs={tabs()}
      activeId={1}
      spaces={[]}
      spaceId="a"
      onClose={onClose}
    />
  ));
  expect(fireEvent.mouseDown(ui.getByRole("tab"), { button: 1 })).toBe(false);
  expect(onClose).not.toHaveBeenCalled();
  setTabs([
    {
      id: 1,
      kind: "git-history",
      title: "History",
      repoRoot: "/work",
      cold: false,
    },
  ]);
  flush();
  fireEvent.mouseDown(ui.getByRole("tab"), { button: 1 });
  expect(onClose).toHaveBeenCalledExactlyOnceWith({ kind: "tab", tabId: 1 });
});

it("commits the insertion gap only for a completed tab drag", () => {
  const ui = render(() => (
    <TabBar
      tabs={[terminal(1, "One"), terminal(2, "Two")]}
      activeId={1}
      spaces={[]}
      spaceId="a"
      onClose={vi.fn()}
    />
  ));
  flush();
  const tab = ui.getByRole("tab", { name: "One" });
  const cells = ui.container.querySelectorAll("[data-tab-id]");
  cells.forEach((cell, index) => {
    vi.spyOn(cell, "getBoundingClientRect").mockReturnValue(
      new DOMRect(index * 100, 0, 100, 25),
    );
  });
  fireEvent.pointerDown(tab, { button: 0, pointerId: 1, clientX: 10 });
  fireEvent.pointerMove(tab, { pointerId: 1, clientX: 185 });
  flush();
  expect(commands.workspaceCommand).not.toHaveBeenCalled();
  fireEvent.pointerCancel(tab, { pointerId: 1 });
  expect(commands.workspaceCommand).not.toHaveBeenCalled();
  fireEvent.pointerDown(tab, { button: 0, pointerId: 2, clientX: 10 });
  fireEvent.pointerMove(tab, { pointerId: 2, clientX: 185 });
  fireEvent.pointerMove(tab, { pointerId: 2, clientX: 125 });
  fireEvent.pointerUp(tab, { button: 0, pointerId: 2, clientX: 185 });
  expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
    kind: "reorderTabByGap",
    tabId: 1,
    gap: 2,
  });
});

it("keeps a short press on its original tab through unrelated pointer events", () => {
  const ui = render(() => (
    <TabBar
      tabs={[terminal(1, "One"), terminal(2, "Two")]}
      activeId={1}
      spaces={[]}
      spaceId="a"
      onClose={vi.fn()}
    />
  ));
  flush();
  const first = ui.getByRole("tab", { name: "One" });
  const original = ui.getByRole("tab", { name: "Two" });
  fireEvent.pointerDown(original, { button: 0, pointerId: 1, clientX: 100 });
  fireEvent.pointerMove(original, { pointerId: 1, clientX: 93 });
  fireEvent.pointerDown(first, { button: 0, pointerId: 2, clientX: 20 });
  fireEvent.pointerUp(first, { button: 0, pointerId: 2, clientX: 20 });
  fireEvent.pointerUp(original, { button: 2, pointerId: 1, clientX: 93 });
  expect(commands.workspaceCommand).not.toHaveBeenCalled();
  fireEvent.pointerUp(first, { button: 0, pointerId: 1, clientX: 93 });
  expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
    kind: "focusTab",
    tabId: 2,
  });
});

describe("dragging a tab over cards", () => {
  let canSplit = true;
  function setup(canSplitOff = true) {
    canSplit = canSplitOff;
    const onKey = vi.fn();
    window.addEventListener("keydown", onKey);
    onTestFinished(() => window.removeEventListener("keydown", onKey));
    const ui = render(() => (
      <div data-terminal-stack="">
        <div class="workspace-card" data-card="1">
          <div class="card-header">
            <TabBar
              tabs={[terminal(1, "One"), terminal(2, "Two")]}
              cardId={1}
              activeId={1}
              spaces={[]}
              spaceId="a"
              onClose={vi.fn()}
              canSplitOff={() => canSplit}
            />
          </div>
        </div>
        <div class="card-content" data-card="1" data-testid="own" />
        <div class="workspace-card" data-card="7">
          <i data-tab-id="7" />
          <i data-tab-id="8" />
        </div>
        <div class="card-content" data-card="7" data-testid="other" />
      </div>
    ));
    flush();
    const frames = ui.container.querySelectorAll(".workspace-card");
    for (const frame of frames)
      vi.spyOn(frame, "getBoundingClientRect").mockReturnValue(
        new DOMRect(0, 0, 400, 400),
      );
    const over = (id: string) => {
      document.elementFromPoint = () => ui.getByTestId(id);
    };
    onTestFinished(() => {
      Reflect.deleteProperty(document, "elementFromPoint");
    });
    const tab = ui.getByRole("tab", { name: "Two" });
    fireEvent.pointerDown(tab, { button: 0, pointerId: 1, clientX: 200 });
    return { ui, tab, over, frames, onKey };
  }
  const at = (clientX: number, clientY: number) => ({
    button: 0,
    pointerId: 1,
    clientX,
    clientY,
  });

  it("splits its own card at the shown edge and ignores its center", () => {
    const { tab, over, frames } = setup();
    over("own");
    fireEvent.pointerMove(tab, at(200, 200));
    expect(frames[0].hasAttribute("data-drop-card")).toBe(false);
    fireEvent.pointerMove(tab, at(390, 200));
    expect(frames[0].getAttribute("data-drop-card")).toBe("right");
    fireEvent.pointerUp(tab, at(390, 200));
    expect(frames[0].hasAttribute("data-drop-card")).toBe(false);
    expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
      kind: "moveToCard",
      tabId: 2,
      targetTabId: 1,
      targetTabs: [1, 2],
      edge: "right",
    });
  });

  it("joins another card in its center and when no split fits", () => {
    const { tab, over, frames } = setup(false);
    over("other");
    fireEvent.pointerMove(tab, at(5, 200));
    expect(frames[1].getAttribute("data-drop-card")).toBe("");
    fireEvent.pointerUp(tab, at(5, 200));
    expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
      kind: "moveToCard",
      tabId: 2,
      targetTabId: 7,
      targetTabs: [7, 8],
    });
  });

  it("drops exactly what was shown, even when the card changed since", () => {
    const { tab, over, frames } = setup();
    over("other");
    fireEvent.pointerMove(tab, at(390, 200));
    expect(frames[1].getAttribute("data-drop-card")).toBe("right");
    canSplit = false;
    frames[1].querySelector("[data-tab-id='8']")?.remove();
    fireEvent.pointerUp(tab, at(390, 200));
    expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
      kind: "moveToCard",
      tabId: 2,
      targetTabId: 7,
      targetTabs: [7, 8],
      edge: "right",
    });
  });

  it("cancels with Escape without sending the key on", () => {
    const { ui, tab, over, frames, onKey } = setup();
    over("other");
    fireEvent.pointerMove(tab, at(5, 200));
    expect(frames[1].getAttribute("data-drop-card")).toBe("left");
    fireEvent.keyDown(ui.getByTestId("own"), { key: "Escape" });
    expect(onKey).not.toHaveBeenCalled();
    expect(frames[1].hasAttribute("data-drop-card")).toBe(false);
    fireEvent.pointerUp(tab, at(5, 200));
    expect(commands.workspaceCommand).not.toHaveBeenCalled();
    fireEvent.keyDown(ui.getByTestId("own"), { key: "Escape" });
    expect(onKey).toHaveBeenCalledOnce();
  });
});

it("cleans up an active drag when its tab disappears", () => {
  const [tabs, setTabs] = createSignal([
    terminal(1, "One"),
    terminal(2, "Two"),
  ]);
  const ui = render(() => (
    <TabBar
      tabs={tabs()}
      activeId={1}
      spaces={[]}
      spaceId="a"
      onClose={vi.fn()}
    />
  ));
  flush();
  const tab = ui.getByRole("tab", { name: "One" });
  const { style } = document.body;
  const previous = style.userSelect;
  style.userSelect = "text";
  try {
    fireEvent.pointerDown(tab, { button: 0, pointerId: 1, clientX: 10 });
    fireEvent.pointerMove(tab, { pointerId: 1, clientX: 18 });
    expect(style.userSelect).toBe("none");
    setTabs((current) => current.slice(1));
    flush();
    expect(style.userSelect).toBe("text");
    const remaining = ui.getByRole("tab", { name: "Two" });
    fireEvent.pointerDown(remaining, { button: 0, pointerId: 2, clientX: 10 });
    fireEvent.pointerUp(remaining, { button: 0, pointerId: 2, clientX: 10 });
    expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
      kind: "focusTab",
      tabId: 2,
    });
  } finally {
    ui.unmount();
    style.userSelect = previous;
  }
});

it("marks a tab from the lines of For you, beside its agent", () => {
  const agent = {
    tabId: 1,
    ptyId: 2,
    leafId: 3,
    activity: "attention" as const,
    title: "Check parser behavior",
    session: null,
    managed: null,
  };
  const ui = render(() => (
    <TabBar
      tabs={[terminal(1, "Shell")]}
      activeId={1}
      spaces={[]}
      spaceId="a"
      onClose={vi.fn()}
      agents={{ a: agent }}
    />
  ));
  const line = (group: "needs" | "new") => ({ tabId: 1, group }) as never;
  expect(ui.getByText("Check parser behavior")).toBeDefined();
  expect(ui.queryByRole("img", { name: /Needs you|New/ })).toBeNull();
  markTabs([line("new")]);
  flush();
  expect(ui.getByRole("img", { name: "New" })).toBeDefined();
  markTabs([line("needs"), line("new")]);
  flush();
  expect(ui.getByRole("img", { name: "Needs you" })).toBeDefined();
  markTabs([]);
  flush();
  expect(ui.queryByRole("img", { name: /Needs you|New/ })).toBeNull();
});

it("matches the context close menu for terminals and editors", async () => {
  const onClose = vi.fn();
  const ui = render(() => (
    <TabBar
      tabs={[
        terminal(1, "Shell"),
        {
          id: 2,
          title: "file.ts",
          cold: false,
          kind: "editor",
          path: "/file.ts",
          dirty: false,
          preview: false,
          overrideLanguage: null,
        },
      ]}
      activeId={1}
      spaces={[]}
      spaceId="a"
      onClose={onClose}
    />
  ));
  const shell = ui.getByRole("tab", { name: "Shell" });
  fireEvent.keyDown(shell, { key: "F10", shiftKey: true });
  flush();
  expect(
    (await screen.findAllByRole("menuitem")).map((item) => item.textContent),
  ).toEqual(["Rename", "Close", "Close tabs to the right", "Close other tabs"]);
  expect(screen.getAllByRole("separator")).toHaveLength(1);
  fireEvent.click(
    await screen.findByRole("menuitem", { name: "Close tabs to the right" }),
  );
  flush();
  expect(onClose).toHaveBeenLastCalledWith({
    kind: "tabsToRight",
    anchorId: 1,
  });
  fireEvent.contextMenu(ui.getByRole("tab", { name: "file.ts" }));
  flush();
  expect(
    (
      (await screen.findByRole("menuitem", {
        name: "Close tabs to the right",
      })) as HTMLButtonElement
    ).disabled,
  ).toBe(true);
  expect(screen.queryByRole("menuitem", { name: "Rename" })).toBeNull();
  expect(screen.getByRole("menuitem", { name: "Close" })).toBeDefined();
  fireEvent.click(
    await screen.findByRole("menuitem", { name: "Close other tabs" }),
  );
  expect(onClose).toHaveBeenLastCalledWith({ kind: "otherTabs", anchorId: 2 });
});

it("returns from the agent launcher and inherits the same terminal cwd as the keyboard shortcut", async () => {
  let back!: () => void;
  const ui = render(() => (
    <TabBar
      tabs={[]}
      activeId={null}
      spaces={[]}
      spaceId="a"
      terminalCwd="/most/recent"
      shortcut={(id) => (id === "tab.new" ? "Ctrl+T" : "")}
      onClose={vi.fn()}
      onLaunchAgents={(restore) => {
        back = restore;
      }}
    />
  ));
  fireEvent.click(ui.getByRole("button", { name: "New tab" }));
  flush();
  fireEvent.click(await screen.findByRole("menuitem", { name: "Agents" }));
  flush();
  back();
  flush();
  const newTerminal = await screen.findByRole("menuitem", { name: "Terminal" });
  expect(newTerminal.textContent).toContain("Ctrl+T");
  fireEvent.click(newTerminal);
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "openTab",
    spaceId: "a",
    activate: true,
    tab: {
      kind: "terminal",
      blocks: false,
      private: false,
      cwd: "/most/recent",
    },
  });
});

it("keeps two workspaces in one checkout distinct even when reordered", () => {
  const first = { ...terminal(1, "zsh"), cwd: "/work/harbor" };
  const second = { ...terminal(2, "zsh"), cwd: "/work/harbor" };
  const [tabs, setTabs] = createSignal([first, second]);
  const groups = new Map([
    [1, { tabs: [1, 3], activeTabId: 3 }],
    [2, { tabs: [2, 4], activeTabId: 4 }],
  ]);
  const ui = render(() => (
    <TabBar
      tabs={tabs()}
      activeId={1}
      workspaces={groups}
      spaces={[]}
      spaceId="a"
      onClose={vi.fn()}
    />
  ));
  const labels = () => ui.getAllByRole("tab").map((n) => n.textContent);
  expect(labels()).toEqual(["harbor", "harbor 2"]);
  setTabs([second, first]);
  flush();
  expect(labels()).toEqual(["harbor 2", "harbor"]);
});

it("the top strip switches to a remembered child and keeps hidden requests visible", () => {
  const first = { ...terminal(1, "zsh"), cwd: "/work/harbor" };
  const second = { ...terminal(2, "zsh"), cwd: "/work/lantern" };
  const onClose = vi.fn();
  markTabs([{ tabId: 3, group: "needs" } as never]);
  const ui = render(() => (
    <TabBar
      tabs={[first, second]}
      activeId={2}
      spaces={[]}
      spaceId="a"
      onClose={onClose}
      workspaces={new Map([[1, { tabs: [1, 3], activeTabId: 3 }]])}
      terminalCwd="/home"
    />
  ));
  flush();
  const bar = ui.getByRole("tablist", { name: "Workspaces" });
  expect(bar.querySelectorAll("[role=tab]")).toHaveLength(2);
  expect(ui.getByLabelText("Needs you")).toBeTruthy();
  const target = ui.getByRole("tab", { name: /harbor/ });
  fireEvent.click(target);
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "focusTab",
    tabId: 3,
  });
  fireEvent.mouseDown(target, { button: 1 });
  expect(onClose).not.toHaveBeenCalled();
  fireEvent.click(ui.getByRole("button", { name: "New workspace" }));
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "openWorkspace",
    spaceId: "a",
    cwd: "/home",
  });
  markTabs([]);
});

it("reveals the selected tab after layout changes and keeps New tab outside the scroller", () => {
  let resized!: ResizeObserverCallback;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: ResizeObserverCallback) {
        resized = callback;
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  const ui = render(() => (
    <TabBar
      tabs={[terminal(1, "Shell"), terminal(2, "Compare designs")]}
      activeId={2}
      spaceId="a"
      spaces={[]}
      onClose={() => {}}
    />
  ));
  flush();
  const active = ui.container.querySelector(
    '[data-tab-active="true"]',
  ) as HTMLElement;
  const list = ui.getByRole("tablist");
  const scroll = list.closest(".overflow-x-auto") as HTMLElement;
  Object.defineProperties(scroll, {
    clientWidth: { value: 300 },
    scrollLeft: { value: 0, writable: true },
  });
  Object.defineProperties(active, {
    offsetLeft: { value: 260 },
    offsetWidth: { value: 180 },
  });
  resized([], {} as ResizeObserver);
  // Its end is at 440, and 20 more keep it clear of the fading edge.
  expect(scroll.scrollLeft).toBe(160);
  expect(scroll.contains(ui.getByRole("button", { name: "New tab" }))).toBe(
    false,
  );
  cleanup();
  vi.unstubAllGlobals();
});

it("keeps the active workspace and add control reachable after a member switch", async () => {
  const tabs = [
    { ...terminal(1, "Shell"), cwd: "/work/Harbor" },
    { ...terminal(2, "Shell"), cwd: "/work/terax" },
    terminal(3, "Checks"),
  ];
  const [last, select] = createSignal(3);
  const ui = render(() => (
    <TabBar
      tabs={tabs.slice(0, 2)}
      workspaces={new Map([[1, { tabs: [1, 3], activeTabId: last() }]])}
      activeId={1}
      spaceId="a"
      spaces={[]}
      onClose={vi.fn()}
    />
  ));
  const workspace = ui.getByRole("tab", { name: "Harbor" });
  workspace.focus();
  select(1);
  flush();
  expect(document.activeElement).toBe(workspace);
  expect(workspace.getAttribute("aria-selected")).toBe("true");
  const button = ui.getByRole("button", { name: "New workspace" });
  expect(ui.getByRole("tablist").parentElement?.contains(button)).toBe(false);
  fireEvent.keyDown(workspace, { key: "ArrowRight" });
  expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
    kind: "focusTab",
    tabId: 2,
  });
});

it("keeps an editor tab's layout stable while auto-save toggles its dirty indicator", () => {
  const editor = (
    dirty: boolean,
  ): Extract<Tab_Serialize, { kind: "editor" }> => ({
    id: 2,
    title: "spec.md",
    cold: false,
    kind: "editor",
    path: "/spec.md",
    dirty,
    preview: false,
    overrideLanguage: null,
  });
  const [tabs, setTabs] = createSignal<Tab_Serialize[]>([editor(false)]);
  const ui = render(() => (
    <TabBar
      tabs={tabs()}
      activeId={2}
      spaces={[]}
      spaceId="a"
      onClose={vi.fn()}
    />
  ));
  flush();
  const tab = ui.getByRole("tab", { name: "spec.md" });
  const layout = () =>
    Array.from(tab.children).map(
      (child) => `${child.tagName}:${child.className}`,
    );
  const cleanLayout = layout();
  const slot = tab.querySelector("[data-dirty-indicator]");
  expect(slot).not.toBeNull();

  setTabs([editor(true)]);
  flush();
  expect(layout()).toEqual(cleanLayout);
  expect(
    slot?.querySelector('[role="img"][aria-label="Unsaved changes"]'),
  ).not.toBeNull();

  setTabs([editor(false)]);
  flush();
  expect(layout()).toEqual(cleanLayout);
  expect(
    slot?.querySelector('[role="img"][aria-label="Unsaved changes"]'),
  ).toBeNull();
});
