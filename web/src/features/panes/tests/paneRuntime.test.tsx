import { App } from "@/app/App";
import type { SpaceView_Serialize, Tab_Serialize } from "@/core/commands";
import type { PaneContentRegistry } from "@/features/panes/PaneContent";
import type { StatusBar } from "@/features/statusbar/StatusBar";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { type ComponentProps, createSignal, flush, onSettled } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const state = vi.hoisted(() => ({
  space: () => undefined as SpaceView_Serialize | undefined,
}));
vi.mock("@/core/state", () => ({ useTopic: () => ({}) }));
vi.mock("@/core/workspace", () => ({
  workspaceTopics: () => ({
    workspace: () => undefined,
    space: () => state.space(),
  }),
}));
vi.mock("@tauri-apps/plugin-os", () => ({ platform: () => "macos" }));
vi.mock("@/features/statusbar/StatusBar", () => ({
  StatusBar(props: ComponentProps<typeof StatusBar>) {
    return (
      <button type="button" onClick={() => props.onCd("/project")}>
        Go to directory
      </button>
    );
  },
}));

const leaf = (id: number) =>
  ({ kind: "leaf", id, cwd: null, slotId: null }) as const;
const terminal: Tab_Serialize = {
  kind: "terminal",
  id: 1,
  title: "Shell",
  cold: false,
  cwd: "/project/src",
  activeLeafId: 3,
  tree: {
    kind: "split",
    id: 2,
    dir: "row",
    children: [leaf(3), leaf(4)],
    ratios: [0.5, 0.5],
  },
  blocks: true,
  private: false,
  customTitle: null,
};
const editor: Tab_Serialize = {
  kind: "editor",
  id: 5,
  title: "File",
  cold: false,
  path: "/project/src/main.rs",
  dirty: false,
  preview: false,
  overrideLanguage: null,
};

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  state.space = () => undefined;
});

function shortcut(
  target: EventTarget,
  key: string,
  options: KeyboardEventInit = {},
) {
  const event = new KeyboardEvent("keydown", {
    bubbles: true,
    cancelable: true,
    key,
    metaKey: true,
    ...options,
  });
  target.dispatchEvent(event);
  return event.defaultPrevented;
}

it("binds search, terminal/editor shortcuts, and directory navigation to the active registered pane", async () => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  const undo = vi.fn();
  const save = vi.fn();
  const openSearch = vi.fn();
  const focus = vi.fn();
  const terminalQuery = vi.fn();
  const clear = vi.fn();
  const cd = vi.fn();
  const toggleInput = vi.fn();
  const blocks = vi.fn();
  const registry: PaneContentRegistry = {
    terminal(props) {
      onSettled(() => {
        const id = props.leaf.id;
        return props.registerCapabilities({
          search: {
            kind: "terminal",
            setQuery: (query) => terminalQuery(id, query),
            focus,
          },
          clear: () => clear(id),
          cd: (path) => cd(id, path),
          toggleInput: () => toggleInput(id),
          navigateBlocks: (direction) => blocks(id, direction),
        });
      });
      return <span>Terminal {props.leaf.id}</span>;
    },
    editor(props) {
      onSettled(() =>
        props.registerCapabilities({
          undo,
          save,
          search: { kind: "editor", open: openSearch, focus },
        }),
      );
      return <span>Editor</span>;
    },
  };
  const [space, setSpace] = createSignal<SpaceView_Serialize>({
    tabs: [terminal, editor],
    activeTabId: terminal.id,
    tabMru: [terminal.id, editor.id],
  });
  state.space = space;
  const { findByRole, getByRole, getByText, queryByRole, unmount } = render(
    () => <App registry={registry} />,
  );
  fireEvent.click(getByRole("button", { name: "Find in tab" }));
  const field = await findByRole<HTMLInputElement>("textbox", { name: "Find" });
  expect(document.activeElement).toBe(field);
  fireEvent.input(field, {
    target: { value: "build" },
  });
  expect(terminalQuery).toHaveBeenCalledExactlyOnceWith(3, "build");
  expect(shortcut(getByText("Terminal 3"), "k")).toBe(true);
  expect(clear).toHaveBeenCalledExactlyOnceWith(3);
  expect(shortcut(window, "ArrowUp")).toBe(true);
  expect(blocks).toHaveBeenCalledExactlyOnceWith(3, -1);
  expect(shortcut(window, "u")).toBe(true);
  expect(toggleInput).toHaveBeenCalledExactlyOnceWith(3);
  expect(shortcut(window, "z")).toBe(false);
  expect(shortcut(window, "f")).toBe(true);
  expect(document.activeElement).toBe(field);
  expect(field.selectionStart).toBe(0);
  expect(field.selectionEnd).toBe(5);
  fireEvent.click(getByRole("button", { name: "Go to directory" }));
  await vi.waitFor(() =>
    expect(cd).toHaveBeenCalledExactlyOnceWith(3, "/project"),
  );

  setSpace((previous) => ({
    ...previous,
    tabs: [{ ...terminal, activeLeafId: 4 }, editor],
  }));
  flush();
  expect(terminalQuery).toHaveBeenLastCalledWith(3, "");
  expect(focus).not.toHaveBeenCalled();
  expect(queryByRole("textbox", { name: "Find" })).toBeNull();
  expect(shortcut(getByText("Terminal 4"), "k")).toBe(true);
  expect(clear).toHaveBeenLastCalledWith(4);
  expect(shortcut(window, "'", { shiftKey: true, code: "Quote" })).toBe(true);
  flush();
  expect(queryByRole("button", { name: "Find in tab" })).toBeNull();
  expect(shortcut(window, "f")).toBe(true);
  const zenField = await findByRole<HTMLInputElement>("textbox", {
    name: "Find",
  });
  expect(zenField.value).toBe("");
  fireEvent.input(zenField, { target: { value: "lint" } });
  expect(terminalQuery).toHaveBeenLastCalledWith(4, "lint");
  fireEvent.keyDown(zenField, { key: "Escape" });
  flush();
  expect(terminalQuery).toHaveBeenLastCalledWith(4, "");
  expect(focus).toHaveBeenCalledOnce();
  expect(shortcut(window, "'", { shiftKey: true, code: "Quote" })).toBe(true);

  setSpace((previous) => ({ ...previous, activeTabId: editor.id }));
  flush();
  fireEvent.click(getByRole("button", { name: "Find in tab" }));
  expect(openSearch).toHaveBeenCalledOnce();
  expect(shortcut(window, "z")).toBe(true);
  expect(shortcut(window, "s")).toBe(true);
  expect(shortcut(window, "f")).toBe(true);
  expect(undo).toHaveBeenCalledOnce();
  expect(openSearch).toHaveBeenCalledTimes(2);
  await vi.waitFor(() => expect(save).toHaveBeenCalledOnce());
  expect(shortcut(window, "u")).toBe(false);
  fireEvent.click(getByRole("button", { name: "Go to directory" }));
  expect(cd).toHaveBeenCalledOnce();

  setSpace((previous) => ({
    ...previous,
    tabs: [terminal],
    activeTabId: null,
  }));
  flush();
  expect(
    getByRole<HTMLButtonElement>("button", { name: "Find in tab" }).disabled,
  ).toBe(true);
  expect(shortcut(window, "s")).toBe(false);
  unmount();
  expect(shortcut(window, "f")).toBe(false);
});
