import type { KeyBinding, ShortcutId, Tab } from "@/core/commands";
import {
  buildShortcuts,
  installShortcuts,
  shellShortcutDisabled,
  tabDigit,
} from "@/features/shortcuts/shortcuts";
import { cleanup, render } from "@solidjs/testing-library";
import { createStore, flush, reconcile } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

afterEach(cleanup);

function key(target: EventTarget, init: KeyboardEventInit) {
  const event = new KeyboardEvent("keydown", {
    bubbles: true,
    cancelable: true,
    ...init,
  });
  target.dispatchEvent(event);
  return event;
}

it("uses macOS Command defaults and respects the focused terminal collision", () => {
  const palette = vi.fn();
  const clear = vi.fn();
  const { getByText, unmount } = render(() => {
    installShortcuts({
      shortcuts: buildShortcuts(true),
      handlers: () => ({
        "commandPalette.open": palette,
        "terminal.clear": clear,
      }),
      isDisabled: (id, event) =>
        shellShortcutDisabled(id, event, { activeTab: null }),
    });
    return (
      <div>
        <span data-terax-terminal-surface="">Terminal</span>
        <button type="button">Toolbar</button>
      </div>
    );
  });
  const terminal = getByText("Terminal");
  const downstream = vi.fn();
  terminal.addEventListener("keydown", downstream);
  expect(key(terminal, { key: "k", metaKey: true }).defaultPrevented).toBe(
    true,
  );
  expect(clear).toHaveBeenCalledOnce();
  expect(palette).not.toHaveBeenCalled();
  expect(downstream).not.toHaveBeenCalled();

  expect(
    key(getByText("Toolbar"), { key: "k", metaKey: true }).defaultPrevented,
  ).toBe(true);
  expect(palette).toHaveBeenCalledOnce();

  unmount();
  expect(key(window, { key: "k", metaKey: true }).defaultPrevented).toBe(false);
  expect(palette).toHaveBeenCalledOnce();
});

it("uses Windows/Linux Ctrl+Shift defaults and shifted tab digits by physical code", () => {
  const open = vi.fn();
  const tab = vi.fn((event: KeyboardEvent) => tabDigit(event, event.shiftKey));
  render(() => {
    installShortcuts({
      shortcuts: buildShortcuts(false),
      handlers: () => ({
        "tab.new": open,
        "tab.selectByIndex": tab,
      }),
    });
    return null;
  });
  expect(key(window, { key: "t", ctrlKey: true }).defaultPrevented).toBe(false);
  expect(key(window, { key: "t", metaKey: true }).defaultPrevented).toBe(false);
  expect(
    key(window, { key: "T", ctrlKey: true, shiftKey: true }).defaultPrevented,
  ).toBe(true);
  expect(open).toHaveBeenCalledOnce();
  expect(
    key(window, { key: "T", ctrlKey: true, shiftKey: true, repeat: true })
      .defaultPrevented,
  ).toBe(false);
  expect(
    key(window, { key: "@", code: "Digit2", ctrlKey: true, shiftKey: true })
      .defaultPrevented,
  ).toBe(true);
  expect(tab).toHaveLastReturnedWith(2);
});

it("keeps Ctrl+F in terminal prompts and Vim but routes find from other text views and the bar", () => {
  const find = vi.fn();
  const custom = vi.fn();
  let textPane = false;
  const [settings, setSettings] = createStore<{
    shortcuts: Partial<Record<ShortcutId, KeyBinding[]>>;
  }>({ shortcuts: {} });
  const ui = render(() => {
    installShortcuts({
      shortcuts: buildShortcuts(false),
      user: () => settings.shortcuts,
      handlers: () => ({ "search.focus": find, "tab.new": custom }),
      allowCtrlF: () => textPane,
      isDisabled: (id, event) =>
        shellShortcutDisabled(id, event, { activeTab: null }),
    });
    return (
      <>
        <span data-terax-terminal-surface="">Terminal</span>
        <span class="cm-vimMode">Vim</span>
        <div data-find-bar="">
          <input aria-label="Find" />
        </div>
        <dialog open aria-modal="true">
          Modal
        </dialog>
      </>
    );
  });
  const chord = { key: "f", ctrlKey: true };
  const terminal = ui.getByText("Terminal");
  expect(key(terminal, chord).defaultPrevented).toBe(false);
  expect(key(terminal, { ...chord, shiftKey: true }).defaultPrevented).toBe(
    true,
  );
  expect(key(ui.getByLabelText("Find"), chord).defaultPrevented).toBe(true);
  textPane = true;
  expect(key(ui.getByText("Vim"), chord).defaultPrevented).toBe(false);
  expect(key(ui.getByText("Modal"), chord).defaultPrevented).toBe(false);
  expect(key(window, { ...chord, isComposing: true }).defaultPrevented).toBe(
    false,
  );
  expect(key(window, chord).defaultPrevented).toBe(true);
  expect(find).toHaveBeenCalledTimes(3);

  setSettings(
    reconcile({ shortcuts: { "tab.new": [{ key: "f", ctrl: true }] } }),
  );
  flush();
  key(window, chord);
  expect(custom).toHaveBeenCalledOnce();
  setSettings(reconcile({ shortcuts: { "search.focus": [] } }));
  flush();
  expect(key(window, chord).defaultPrevented).toBe(false);
  expect(find).toHaveBeenCalledTimes(3);
});

it("leaves text editing shortcuts inside the search fields", () => {
  const pane = document.createElement("div");
  pane.setAttribute("data-find-bar", "");
  const input = pane.appendChild(document.createElement("input"));
  const event = key(input, { key: "z", ctrlKey: true });
  const activeTab = {
    kind: "editor",
    id: 2,
    title: "File",
    cold: false,
    path: "/file",
    dirty: false,
    preview: false,
    overrideLanguage: null,
  } as const;
  expect(shellShortcutDisabled("editor.undo", event, { activeTab })).toBe(true);
  expect(shellShortcutDisabled("editor.redo", event, { activeTab })).toBe(true);
  expect(shellShortcutDisabled("editor.save", event, { activeTab })).toBe(
    false,
  );
});

it("reads replacement overrides and gives a recorded logical key priority", () => {
  const [settings, setSettings] = createStore<{
    shortcuts: Partial<Record<ShortcutId, KeyBinding[]>>;
  }>({ shortcuts: {} });
  const original = settings.shortcuts;
  const open = vi.fn();
  const preview = vi.fn();
  render(() => {
    installShortcuts({
      shortcuts: buildShortcuts(true),
      user: () => settings.shortcuts,
      handlers: () => ({ "tab.new": open, "tab.newPreview": preview }),
    });
    return null;
  });
  key(window, { key: "t", metaKey: true });
  expect(open).toHaveBeenCalledOnce();
  setSettings(
    reconcile({
      shortcuts: { "tab.newPreview": [{ key: "t", meta: true, ctrl: null }] },
    }),
  );
  flush();
  expect(settings.shortcuts).toBe(original);
  key(window, { key: "t", code: "KeyD", metaKey: true });
  expect(open).toHaveBeenCalledOnce();
  expect(preview).toHaveBeenCalledOnce();
  setSettings(reconcile({ shortcuts: { "tab.new": [] } }));
  flush();
  expect(key(window, { key: "t", metaKey: true }).defaultPrevented).toBe(false);
});

it("gates editor, Blocks, pane swapping, sidebar and selection in their existing contexts", () => {
  const tab: Tab = {
    kind: "terminal",
    id: 1,
    title: "Terminal",
    cold: false,
    blocks: true,
    private: false,
    activeLeafId: 1,
    tree: { kind: "leaf", id: 1 },
  };
  const target = document.createElement("div");
  target.setAttribute("data-terax-terminal-surface", "");
  const event = key(target, { key: "b", metaKey: true });
  const disabled = (
    id: ShortcutId,
    activeTab: Tab | null = tab,
    hasSelection = false,
  ) =>
    shellShortcutDisabled(id, event, {
      activeTab,
      hasSelection: () => hasSelection,
    });
  expect(disabled("editor.save")).toBe(true);
  expect(
    disabled("editor.save", {
      kind: "editor",
      id: 2,
      title: "File",
      cold: false,
      path: "/file",
      dirty: false,
      preview: false,
    }),
  ).toBe(false);
  expect(disabled("blocks.prev")).toBe(false);
  expect(disabled("blocks.prev", { ...tab, blocks: false })).toBe(true);
  expect(disabled("pane.swapLeft")).toBe(true);
  expect(disabled("sidebar.toggle")).toBe(true);
  expect(disabled("ai.askSelection")).toBe(true);
  expect(disabled("ai.askSelection", tab, true)).toBe(false);
});
