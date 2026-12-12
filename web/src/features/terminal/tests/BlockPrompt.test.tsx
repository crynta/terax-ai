import type { BlockMode } from "@/features/terminal/block/lib/modeMachine";
import type { createShellEditor } from "@/features/terminal/block/lib/shellEditorCore";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import BlockPrompt from "../BlockPrompt";

const mocks = vi.hoisted(() => {
  function leaf(mode: BlockMode, draft: string) {
    const listeners = new Set<() => void>();
    const state = {
      mode,
      draft,
      inputActive: false,
      focus: null as (() => void) | null,
      paste: null as ((text: string) => void) | null,
      keyDown: null as ((event: KeyboardEvent) => boolean) | null,
      changed: vi.fn(),
      controller: { clearSelection: vi.fn().mockReturnValue(true) },
      getMode: () => state.mode,
      subscribeMode: vi.fn((listener: () => void) => {
        listeners.add(listener);
        return () => listeners.delete(listener);
      }),
      changeMode: (next: BlockMode) => {
        state.mode = next;
        for (const listener of listeners) listener();
      },
    };
    return state;
  }

  function editor(options: Parameters<typeof createShellEditor>[0]) {
    let value = "";
    return {
      options,
      setValue: vi.fn((text: string) => {
        value = text;
        options.onChange?.(text);
      }),
      getValue: () => value,
      focus: vi.fn(),
      setEditable: vi.fn(),
      setPlaceholder: vi.fn(),
      retheme: vi.fn(),
      destroy: vi.fn(),
      view: {
        contentDOM: options.parent,
        hasFocus: true,
        state: {
          replaceSelection: vi.fn((text: string) => ({ text })),
          selection: { main: { empty: true } },
        },
        dispatch: vi.fn(),
      },
    };
  }

  return {
    leaf,
    states: new Map<number, ReturnType<typeof leaf>>(),
    createEditor: vi.fn(editor),
    visualSettings: vi.fn(),
    runScopeHandlers: vi.fn().mockReturnValue(true),
    focusTerminal: vi.fn(),
    selectedText: vi.fn(),
    submit: vi.fn(),
    interrupt: vi.fn(),
    commands: {
      historyCommands: vi.fn().mockResolvedValue(["git"]),
      historyRecord: vi.fn().mockResolvedValue(undefined),
      historySuggest: vi.fn().mockResolvedValue("git status"),
      historyList: vi.fn().mockResolvedValue(["git status"]),
    },
  };
});

vi.mock("@/core/commands", () => ({ commands: mocks.commands }));
vi.mock("@codemirror/view", () => ({
  runScopeHandlers: mocks.runScopeHandlers,
}));
vi.mock("@/features/terminal/block/lib/shellEditorCore", () => ({
  createShellEditor: mocks.createEditor,
  shellPlaceholder: (shortcut: string) => `Hint ${shortcut}`,
}));
vi.mock("@/features/terminal/ghostty/ghosttyBlockSessions", () => ({
  ensureGhosttyBlocks: (id: number) => mocks.states.get(id),
}));
vi.mock("@/features/terminal/ghostty/ghosttySession", () => ({
  focusGhosttySession: mocks.focusTerminal,
  ghosttyCwdForLeaf: (id: number) => `/fixture/${id}`,
  ghosttySelectionForLeaf: mocks.selectedText,
  submitToGhosttySession: mocks.submit,
  interruptGhosttySession: mocks.interrupt,
}));
vi.mock("../terminalSettings", () => ({
  createTerminalVisualSettings: mocks.visualSettings,
}));

function settings() {
  const [font, setFont] = createSignal({
    family: "Monaco",
    size: 14,
    weight: "400",
  });
  const [themeRevision, setThemeRevision] = createSignal(0);
  mocks.visualSettings.mockReturnValue({ font, themeRevision });
  return { setFont, setThemeRevision };
}

function lastEditor() {
  const entry = mocks.createEditor.mock.results.at(-1);
  if (entry?.type !== "return") throw new Error("Missing editor");
  return entry.value;
}

afterEach(() => {
  cleanup();
  mocks.states.clear();
  vi.clearAllMocks();
});

it.each(["ready", "unfocused", "running", "other", "unmounted"])(
  "retries a refused prompt focus only while the same tab still needs it (%s)",
  (next) => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const outside = document.body.appendChild(document.createElement("button"));
    try {
      const leaf = mocks.leaf("prompt", "");
      mocks.states.set(3, leaf);
      settings();
      const [focused, setFocused] = createSignal(false);
      const ui = render(() => (
        <BlockPrompt leafId={3} focused={focused()} shortcut="Ctrl U" />
      ));
      flush();
      const handle = lastEditor();
      const target = handle.view.contentDOM;
      target.tabIndex = -1;
      handle.view.hasFocus = false;
      setFocused(true);
      flush();
      expect(handle.focus).toHaveBeenCalled();
      expect(document.activeElement).not.toBe(target);

      if (next === "unfocused") setFocused(false);
      if (next === "running") leaf.changeMode("running");
      if (next === "other") outside.focus();
      if (next === "unmounted") ui.unmount();
      flush();
      handle.focus.mockClear().mockImplementation(() => target.focus());
      vi.advanceTimersByTime(600);
      expect(handle.focus).toHaveBeenCalledTimes(next === "ready" ? 1 : 0);
      if (next === "ready") expect(document.activeElement).toBe(target);
      if (next === "other") expect(document.activeElement).toBe(outside);
    } finally {
      outside.remove();
      vi.useRealTimers();
    }
  },
);

it("retargets drafts and editor hooks through prompt, running, hidden and plain leaves", () => {
  const primary = mocks.leaf("prompt", "primary");
  const secondary = mocks.leaf("plain", "secondary");
  mocks.states.set(7, primary);
  mocks.states.set(8, secondary);
  settings();
  const [leaf, setLeaf] = createSignal(7);
  const [focused, setFocused] = createSignal(false);
  render(() => (
    <BlockPrompt leafId={leaf()} focused={focused()} shortcut="Ctrl U" />
  ));
  flush();

  const first = lastEditor();
  expect(first.setValue).toHaveBeenCalledWith("primary");
  expect(first.setEditable).toHaveBeenLastCalledWith(true);
  expect(first.focus).not.toHaveBeenCalled();
  expect(primary.inputActive).toBe(true);
  setFocused(true);
  flush();
  expect(first.focus).toHaveBeenCalledOnce();

  primary.changeMode("running");
  flush();
  expect(first.setEditable).toHaveBeenLastCalledWith(false);
  expect(first.focus).toHaveBeenCalledTimes(1);
  primary.changeMode("prompt");
  flush();
  expect(first.setEditable).toHaveBeenLastCalledWith(true);

  first.setValue("saved primary");
  setLeaf(8);
  flush();
  expect(mocks.createEditor).toHaveBeenCalledOnce();
  expect(first.destroy).toHaveBeenCalledOnce();
  expect(primary.draft).toBe("saved primary");
  expect(primary.focus).toBeNull();
  expect(primary.keyDown).toBeNull();
  expect(primary.paste).toBeNull();
  fireEvent.click(
    screen.getByRole("button", { name: "Type directly in the terminal" }),
  );
  expect(mocks.focusTerminal).toHaveBeenCalledWith(8);

  secondary.changeMode("prompt");
  flush();
  const other = lastEditor();
  expect(other.setValue).toHaveBeenCalledWith("secondary");
  expect(other.focus).toHaveBeenCalledOnce();
  other.setValue("saved secondary");

  setLeaf(7);
  flush();
  expect(other.destroy).toHaveBeenCalledOnce();
  expect(secondary.draft).toBe("saved secondary");
  expect(lastEditor().setValue).toHaveBeenCalledWith("saved primary");
});

it("routes command history, paste, shortcuts, interrupt and live presentation settings", async () => {
  const leaf = mocks.leaf("prompt", "");
  mocks.states.set(3, leaf);
  const { setFont, setThemeRevision } = settings();
  const [shortcut, setShortcut] = createSignal("Ctrl U");
  render(() => <BlockPrompt leafId={3} focused shortcut={shortcut()} />);
  flush();

  const handle = lastEditor();
  expect(mocks.visualSettings).toHaveBeenCalledWith(false);
  expect(handle.options.fontSize).toBe(14);
  expect(handle.options.getCwd?.()).toBe("/fixture/3");
  await Promise.resolve();
  expect(handle.options.commandNames?.()).toEqual(["git"]);
  expect(await handle.options.suggest?.("git st")).toBe("git status");
  expect(await handle.options.historyList?.("git", 50)).toEqual(["git status"]);
  expect(mocks.commands.historyList).toHaveBeenCalledWith("git", 50);

  handle.options.onSubmit("rg terax");
  expect(mocks.commands.historyRecord).toHaveBeenCalledWith("rg terax");
  expect(mocks.submit).toHaveBeenCalledWith(3, "rg terax");
  expect(handle.options.commandNames?.()).toEqual(["rg", "git"]);
  handle.options.onInterrupt();
  expect(mocks.interrupt).toHaveBeenCalledWith(3);
  expect(handle.options.onEscape?.()).toBe(true);
  expect(leaf.controller.clearSelection).toHaveBeenCalledOnce();

  leaf.paste?.("text");
  expect(handle.view.dispatch).toHaveBeenCalledWith({ text: "text" });
  const key = new KeyboardEvent("keydown", { key: "ArrowUp" });
  expect(leaf.keyDown?.(key)).toBe(true);
  expect(mocks.runScopeHandlers).toHaveBeenCalledWith(
    handle.view,
    key,
    "editor",
  );

  const setData = vi.fn();
  mocks.selectedText.mockReturnValue("terminal selection");
  const copy = () => {
    const event = new Event("copy", { bubbles: true, cancelable: true });
    Object.defineProperty(event, "clipboardData", { value: { setData } });
    handle.options.parent.dispatchEvent(event);
    return event;
  };
  expect(copy().defaultPrevented).toBe(true);
  expect(setData).toHaveBeenCalledWith("text/plain", "terminal selection");
  handle.view.state.selection.main.empty = false;
  expect(copy().defaultPrevented).toBe(false);
  expect(setData).toHaveBeenCalledOnce();

  setFont({ family: "Menlo", size: 17, weight: "500" });
  setShortcut("Alt S");
  flush();
  expect(handle.retheme).toHaveBeenLastCalledWith("Menlo", 17, "500");
  expect(handle.setPlaceholder).toHaveBeenLastCalledWith("Hint Alt S");
  const earlier = handle.retheme.mock.calls.length;
  setThemeRevision(1);
  flush();
  expect(handle.retheme.mock.calls).toHaveLength(earlier + 1);
  expect(handle.retheme).toHaveBeenLastCalledWith("Menlo", 17, "500");
});
