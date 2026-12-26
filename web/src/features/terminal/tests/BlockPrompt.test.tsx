import { WorkspaceInputBar } from "@/features/input-bar/WorkspaceInputBar";
import type { BlockMode } from "@/features/terminal/block/lib/modeMachine";
import type { createShellEditor } from "@/features/terminal/block/lib/shellEditorCore";
import type { GhosttyBlockSession } from "@/features/terminal/ghostty/ghosttyBlockSessions";
import type { queuePromptPaste } from "@/features/terminal/ghostty/ghosttySession";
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
      paste: null as GhosttyBlockSession["paste"],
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
      copySelection: vi.fn<() => string | null>(() => null),
      focus: vi.fn(),
      setEditable: vi.fn(),
      setPlaceholder: vi.fn(),
      retheme: vi.fn(),
      destroy: vi.fn(),
      view: {
        contentDOM: options.parent,
        hasFocus: true,
        state: {
          lineBreak: "\n",
          replaceSelection: vi.fn((text: string) => ({ text })),
          selection: { main: { empty: true }, ranges: [{ empty: true }] },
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
    writeText: vi.fn().mockResolvedValue(undefined),
    pendingCopy: vi.fn(() => false),
    copyNativeSelection: vi.fn(),
    selectedText: vi.fn(),
    submit: vi.fn().mockReturnValue(true),
    interrupt: vi.fn(),
    queuePromptPaste: vi.fn<typeof queuePromptPaste>(),
    commands: {
      historyCommands: vi.fn().mockResolvedValue(["git"]),
      historyRecord: vi.fn().mockResolvedValue(undefined),
      historySuggest: vi.fn().mockResolvedValue("git status"),
      historyList: vi.fn().mockResolvedValue(["git status"]),
    },
  };
});

vi.mock("@/core/commands", () => ({ commands: mocks.commands }));
vi.mock(import("../lib/terminalClipboard"), async (original) => ({
  ...(await original()),
  hasPendingTerminalCopy: mocks.pendingCopy,
  writeTerminalClipboard: mocks.writeText,
}));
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
  copyNativeSelectionForLeaf: mocks.copyNativeSelection,
  focusGhosttySession: mocks.focusTerminal,
  ghosttyCwdForLeaf: (id: number) => `/fixture/${id}`,
  ghosttySelectionForLeaf: mocks.selectedText,
  submitToGhosttySession: mocks.submit,
  interruptGhosttySession: mocks.interrupt,
  queuePromptPaste: mocks.queuePromptPaste,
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

it.each(
  ["ready", "wrapper", "unfocused", "running", "other", "unmounted"].flatMap(
    (next) => [
      { next, reason: "activation" },
      { next, reason: "explicit focus" },
    ],
  ),
)(
  "retries refused prompt focus after $reason only while the same tab needs it ($next)",
  ({ next, reason }) => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const outside = document.body.appendChild(document.createElement("button"));
    try {
      const leaf = mocks.leaf("prompt", "");
      mocks.states.set(3, leaf);
      settings();
      const [focused, setFocused] = createSignal(reason === "explicit focus");
      const ui = render(() => (
        <>
          <div
            data-pane-leaf="3"
            data-pane-focused="true"
            tabindex="-1"
            data-testid="pane"
          />
          <BlockPrompt leafId={3} focused={focused()} shortcut="Ctrl U" />
        </>
      ));
      flush();
      const handle = lastEditor();
      const target = handle.view.contentDOM;
      target.tabIndex = -1;
      handle.view.hasFocus = false;
      handle.focus.mockClear();
      if (next === "wrapper") ui.getByTestId("pane").focus();
      if (reason === "explicit focus") leaf.focus?.();
      else setFocused(true);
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
      const retry = next === "ready" || next === "wrapper";
      expect(handle.focus).toHaveBeenCalledTimes(retry ? 1 : 0);
      if (retry) expect(document.activeElement).toBe(target);
      if (next === "other") expect(document.activeElement).toBe(outside);
    } finally {
      outside.remove();
      vi.useRealTimers();
    }
  },
);

it.each([
  { mode: "running", assistantVisible: true },
  { mode: "running", assistantVisible: false },
  { mode: "prompt", assistantVisible: true },
] as const)(
  "returns focus to the prompt after choosing Shell while $mode (AI visible: $assistantVisible)",
  ({ mode, assistantVisible }) => {
    const state = mocks.leaf(mode, "");
    mocks.states.set(3, state);
    settings();
    const [assistant, setAssistant] = createSignal(assistantVisible);
    const ui = render(() => (
      <WorkspaceInputBar
        native={false}
        block
        terminal
        cwd={null}
        home={null}
        prompt={BlockPrompt}
        leafId={3}
        assistantVisible={assistant()}
        onMode={(mode) => setAssistant(mode === "ai")}
        registry={{ chat: () => <textarea /> }}
      />
    ));
    flush();
    const handle = lastEditor();
    const target = handle.view.contentDOM;
    target.tabIndex = -1;
    handle.focus.mockClear().mockImplementation(() => target.focus());
    const button = ui.getByRole("button", { name: "Shell" });
    button.focus();
    fireEvent.click(button);
    flush();
    if (mode === "running") {
      expect(handle.focus).not.toHaveBeenCalled();
      state.changeMode("prompt");
      flush();
    }
    expect(document.activeElement).toBe(target);
  },
);

it("keeps the active search field when the shell prompt returns", () => {
  const state = mocks.leaf("running", "draft");
  mocks.states.set(3, state);
  settings();
  const ui = render(() => (
    <>
      <input aria-label="Find" />
      <div data-pane-leaf="3" tabindex="-1" data-testid="pane" />
      <BlockPrompt leafId={3} focused shortcut="Ctrl U" />
    </>
  ));
  flush();
  const handle = lastEditor();
  const target = handle.view.contentDOM;
  target.tabIndex = -1;
  handle.focus.mockClear().mockImplementation(() => target.focus());
  const find = ui.getByLabelText("Find");
  find.focus();
  state.changeMode("prompt");
  flush();
  expect(document.activeElement).toBe(find);
  expect(handle.focus).not.toHaveBeenCalled();

  ui.getByTestId("pane").focus();
  state.changeMode("running");
  flush();
  state.changeMode("prompt");
  flush();
  expect(document.activeElement).toBe(target);
  expect(handle.focus).toHaveBeenCalledOnce();
});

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

it("keeps delayed clipboard text in the original editable prompt", () => {
  const leaf = mocks.leaf("prompt", "");
  mocks.states.set(3, leaf);
  settings();
  render(() => <BlockPrompt leafId={3} focused shortcut="Ctrl U" />);
  flush();
  const { view, options } = lastEditor();
  const paste = (deferred: boolean) => {
    mocks.queuePromptPaste.mockReturnValueOnce(deferred);
    const event = Object.assign(
      new Event("paste", { bubbles: true, cancelable: true }),
      { clipboardData: { getData: () => "snapshot" } },
    );
    view.contentDOM.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(deferred);
    const call = mocks.queuePromptPaste.mock.calls.at(-1);
    if (!call) throw new Error("Missing prompt paste");
    const [id, text, insert] = call;
    expect([id, text]).toEqual([3, "snapshot"]);
    return insert;
  };
  paste(false);
  expect(view.dispatch).not.toHaveBeenCalled();
  paste(true)("current");
  expect(view.dispatch).toHaveBeenCalledWith(
    { text: "current" },
    { userEvent: "input.paste", scrollIntoView: true },
  );
  const interrupted = paste(true);
  options.onInterrupt();
  interrupted("interrupted");
  const moved = paste(true);
  options.onPasteTargetChange?.();
  moved("moved");
  const submitted = paste(true);
  options.onSubmit("echo test");
  submitted("submitted");
  const blurred = paste(true);
  view.contentDOM.dispatchEvent(new Event("blur"));
  blurred("blurred");
  const running = paste(true);
  leaf.changeMode("running");
  flush();
  running("running");
  leaf.changeMode("prompt");
  flush();
  const closed = paste(true);
  cleanup();
  closed("closed");
  expect(view.dispatch).toHaveBeenCalledOnce();
});

it("captures the prompt selection when the terminal input receives a paste", () => {
  const leaf = mocks.leaf("prompt", "git status");
  mocks.states.set(3, leaf);
  settings();
  render(() => <BlockPrompt leafId={3} focused shortcut="Ctrl U" />);
  flush();
  const { view, options, focus } = lastEditor();
  focus.mockClear();
  const snapshot = Promise.resolve("copied");
  mocks.queuePromptPaste.mockReturnValueOnce(true);
  leaf.paste?.(snapshot);
  expect(focus).toHaveBeenCalledOnce();
  expect(mocks.queuePromptPaste).toHaveBeenCalledWith(
    3,
    snapshot,
    expect.any(Function),
  );
  const insert = mocks.queuePromptPaste.mock.calls[0][2];
  options.onPasteTargetChange?.();
  insert("copied");
  expect(view.dispatch).not.toHaveBeenCalled();
  expect(focus).toHaveBeenCalledOnce();
  leaf.paste?.("x", "type");
  expect(mocks.queuePromptPaste).toHaveBeenCalledOnce();
  expect(view.dispatch).toHaveBeenCalledWith(
    { text: "x" },
    { userEvent: "input.type" },
  );
});

it("routes command history, paste, shortcuts, interrupt and live presentation settings", async () => {
  const leaf = mocks.leaf("prompt", "");
  mocks.states.set(3, leaf);
  mocks.commands.historyCommands.mockResolvedValueOnce(["git", "rg"]);
  const { setFont, setThemeRevision } = settings();
  const [shortcut, setShortcut] = createSignal("Ctrl U");
  render(() => <BlockPrompt leafId={3} focused shortcut={shortcut()} />);
  flush();

  const handle = lastEditor();
  expect(mocks.visualSettings).toHaveBeenCalledWith(false);
  expect(handle.options.fontSize).toBe(14);
  expect(handle.options.getCwd?.()).toBe("/fixture/3");

  mocks.submit.mockReturnValueOnce(false);
  expect(handle.options.onSubmit("ls -l")).toBe(false);
  expect(mocks.commands.historyRecord).not.toHaveBeenCalled();
  expect(handle.options.commandNames?.()).toEqual([]);

  expect(handle.options.onSubmit("rg terax")).toBe(true);
  expect(mocks.commands.historyRecord).toHaveBeenCalledExactlyOnceWith(
    "rg terax",
  );
  expect(mocks.submit).toHaveBeenLastCalledWith(3, "rg terax");
  // Loading the initial names must preserve the command we just submitted.
  await Promise.resolve();
  expect(handle.options.commandNames?.()).toEqual(["rg", "git"]);
  expect(await handle.options.suggest?.("git st")).toBe("git status");
  expect(await handle.options.historyList?.("git", 50)).toEqual(["git status"]);
  expect(mocks.commands.historyList).toHaveBeenCalledWith("git", 50);

  handle.options.onInterrupt();
  expect(mocks.interrupt).toHaveBeenCalledWith(3);
  expect(handle.options.onEscape?.()).toBe(true);
  expect(leaf.controller.clearSelection).toHaveBeenCalledOnce();

  leaf.paste?.("text");
  expect(handle.view.dispatch).toHaveBeenCalledWith(
    { text: "text" },
    { userEvent: "input.paste" },
  );
  const key = new KeyboardEvent("keydown", { key: "ArrowUp" });
  expect(leaf.keyDown?.(key)).toBe(true);
  expect(mocks.runScopeHandlers).toHaveBeenCalledWith(
    handle.view,
    key,
    "editor",
  );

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

it.each(["copy", "cut"])(
  "routes %s to selected output when the prompt has no selection",
  (type) => {
    mocks.states.set(3, mocks.leaf("prompt", "git status"));
    settings();
    render(() => <BlockPrompt leafId={3} focused shortcut="Ctrl U" />);
    flush();
    const handle = lastEditor();
    const setData = vi.fn();
    mocks.selectedText.mockReturnValueOnce("terminal selection");
    const dispatch = (handled = false) => {
      const event = new Event(type, { bubbles: true, cancelable: true });
      if (handled) event.preventDefault();
      Object.defineProperty(event, "clipboardData", { value: { setData } });
      handle.options.parent.dispatchEvent(event);
      return event;
    };
    expect(dispatch().defaultPrevented).toBe(true);
    expect(setData).toHaveBeenCalledWith("text/plain", "terminal selection");
    mocks.copyNativeSelection.mockReturnValueOnce(true);
    expect(dispatch().defaultPrevented).toBe(true);
    expect(mocks.copyNativeSelection).toHaveBeenLastCalledWith(3);
    expect(mocks.selectedText).toHaveBeenCalledOnce();
    expect(dispatch(true).defaultPrevented).toBe(true);
    const selection = handle.view.state.selection;
    selection.ranges = [selection.main, { empty: false }];
    expect(dispatch().defaultPrevented).toBe(false);
    selection.main.empty = false;
    selection.ranges = [selection.main];
    expect(dispatch().defaultPrevented).toBe(false);
    expect(mocks.copyNativeSelection).toHaveBeenCalledTimes(2);
    expect(setData).toHaveBeenCalledOnce();
    selection.main.empty = true;
    expect(dispatch().defaultPrevented).toBe(false);
    cleanup();
    expect(dispatch().defaultPrevented).toBe(false);
    expect(mocks.copyNativeSelection).toHaveBeenCalledTimes(3);
  },
);

it.each(["copy", "cut"])(
  "keeps the editor's %s ahead of an older pending native write",
  (type) => {
    mocks.states.set(3, mocks.leaf("prompt", "git status"));
    settings();
    render(() => <BlockPrompt leafId={3} focused shortcut="Ctrl U" />);
    flush();
    const handle = lastEditor();
    const target = handle.options.parent;
    const selection = handle.view.state.selection;
    const dispatch = (text: string) => {
      selection.ranges = [{ empty: false }];
      const getData = vi.fn(() => "");
      target.addEventListener(
        type,
        (event) => {
          event.preventDefault();
          getData.mockReturnValue(text);
          if (type === "cut") selection.ranges = [{ empty: true }];
        },
        { once: true },
      );
      target.dispatchEvent(
        Object.assign(new Event(type, { bubbles: true, cancelable: true }), {
          clipboardData: { getData },
        }),
      );
      return getData;
    };
    expect(dispatch("normal")).not.toHaveBeenCalled();
    expect(mocks.writeText).not.toHaveBeenCalled();
    mocks.pendingCopy.mockReturnValueOnce(true);
    expect(dispatch("git\nstatus")).toHaveBeenCalledWith("text/plain");
    expect(mocks.writeText).toHaveBeenCalledExactlyOnceWith("git\nstatus");
    mocks.pendingCopy.mockReturnValueOnce(true);
    dispatch("");
    expect(mocks.writeText).toHaveBeenCalledOnce();
    expect(mocks.copyNativeSelection).not.toHaveBeenCalled();
    cleanup();
    expect(dispatch("after unmount")).not.toHaveBeenCalled();
  },
);

it("does not enqueue the viewport preview after a full native copy", () => {
  mocks.states.set(3, mocks.leaf("prompt", "git status"));
  settings();
  render(() => <BlockPrompt leafId={3} focused shortcut="Ctrl U" />);
  flush();
  mocks.copyNativeSelection.mockReturnValueOnce(true);
  mocks.pendingCopy.mockReturnValue(true);
  try {
    const event = Object.assign(
      new Event("copy", { bubbles: true, cancelable: true }),
      {
        clipboardData: { getData: () => "preview" },
      },
    );
    lastEditor().options.parent.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    expect(mocks.copyNativeSelection).toHaveBeenCalledOnce();
    expect(mocks.writeText).not.toHaveBeenCalled();
  } finally {
    mocks.pendingCopy.mockReturnValue(false);
  }
});

it("handles Ctrl+Shift+C before the editor can treat it as Ctrl+C", () => {
  const leaf = mocks.leaf("prompt", "git status");
  mocks.states.set(3, leaf);
  settings();
  render(() => <BlockPrompt leafId={3} focused shortcut="Ctrl U" />);
  flush();
  const { options, view } = lastEditor();
  const chord = (key = "c", shiftKey = true) =>
    new KeyboardEvent("keydown", {
      bubbles: true,
      cancelable: true,
      ctrlKey: true,
      shiftKey,
      key,
      code: "KeyC",
    });
  const send = (event: KeyboardEvent) => {
    options.parent.dispatchEvent(event);
    return event.defaultPrevented;
  };
  mocks.copyNativeSelection.mockReturnValueOnce(true);
  expect(send(chord())).toBe(true);
  expect(mocks.copyNativeSelection).toHaveBeenCalledExactlyOnceWith(3);
  expect(mocks.writeText).not.toHaveBeenCalled();
  mocks.selectedText.mockReturnValueOnce("terminal selection");
  expect(send(chord("С"))).toBe(true);
  expect(mocks.writeText).toHaveBeenCalledExactlyOnceWith("terminal selection");
  expect(send(chord("c", false))).toBe(false);
  expect(send(chord("j"))).toBe(false);

  const { selection } = view.state;
  const { copySelection } = lastEditor();
  expect(copySelection).toHaveBeenCalledTimes(2);
  selection.ranges = [{ empty: false }, selection.main, { empty: false }];
  copySelection.mockReturnValueOnce("git\nstatus");
  expect(leaf.keyDown?.(chord("C"))).toBe(true);
  expect(mocks.runScopeHandlers).not.toHaveBeenCalled();
  expect(mocks.writeText).toHaveBeenLastCalledWith("git\nstatus");
  expect(mocks.copyNativeSelection).toHaveBeenCalledTimes(2);
});
