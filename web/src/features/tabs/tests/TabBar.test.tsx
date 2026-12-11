import { commands, type Tab_Serialize } from "@/core/commands";
import { TabBar } from "@/features/tabs/TabBar";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@/core/commands", () => ({
  commands: { workspaceCommand: vi.fn().mockResolvedValue(null) },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

function terminal(id: number, title: string): Tab_Serialize {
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

it("displays attention and completion projected by the agent topic", () => {
  const [attention, setAttention] = createSignal(true);
  const ui = render(() => (
    <TabBar
      tabs={[terminal(1, "Shell")]}
      activeId={1}
      spaces={[]}
      spaceId="a"
      onClose={vi.fn()}
      agents={{
        a: {
          tabId: 1,
          ptyId: 2,
          leafId: 3,
          activity: attention() ? "attention" : "finished",
          session: null,
          managed: null,
        },
      }}
    />
  ));
  expect(ui.getByLabelText("Agent needs attention")).toBeDefined();
  setAttention(false);
  flush();
  expect(ui.getByLabelText("Agent finished")).toBeDefined();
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
