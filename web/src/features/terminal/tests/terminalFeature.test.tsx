import { commands } from "@/core/commands";
import type { PaneContentRegistry } from "@/features/panes/PaneContent";
import type { PaneCapabilities } from "@/features/panes/paneRuntime";
import { ghosttyPtyIdForLeaf } from "@/features/terminal/ghostty/ghosttySession";
import { cleanup, render } from "@solidjs/testing-library";
import { type ComponentProps, createSignal, flush, onSettled } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import type { TerminalSearchController } from "../search/TerminalSearchController";
import type { TerminalPane } from "../TerminalPane";
import { createTerminalFeature } from "../terminalFeature";

const { handle, search, drop, shell, blocks } = vi.hoisted(() => ({
  handle: {
    focus: vi.fn(),
    writeAtPrompt: vi.fn(),
    atEnd: vi.fn(),
    toEnd: vi.fn(),
    getSelection: vi.fn(),
  },
  search: {
    onMatches: undefined as TerminalSearchController["onMatches"],
    snapshot: () => ({ query: "" }),
    findNext: vi.fn(),
    findPrevious: vi.fn(),
    clearDecorations: vi.fn(),
  },
  shell: vi.fn(),
  blocks: vi.fn(),
  drop: { target: () => null },
}));
vi.mock("../launchAgentGroup", () => ({
  createAgentGroupLauncher: () => vi.fn(),
}));
vi.mock("../terminalFileDrop", () => ({ createTerminalFileDrop: () => drop }));
vi.mock("@/core/commands", () => ({
  commands: { ptySessionShell: shell, workspacePane: vi.fn(async () => null) },
}));
vi.mock("@/features/terminal/ghostty/ghosttySession", () => ({
  ghosttyPtyIdForLeaf: vi.fn(),
  clearGhosttySession: vi.fn(),
  disposeGhosttySession: vi.fn(),
}));
vi.mock("@/features/terminal/ghostty/blockSessionRegistry", () => ({
  ghosttyBlocks: blocks,
}));
let searchReady: (controller: TerminalSearchController) => void;
vi.mock("../TerminalPane", () => ({
  TerminalPane(props: ComponentProps<typeof TerminalPane>) {
    onSettled(() => {
      props.registerHandle?.(props.leafId, handle);
      props.onPty?.(88);
      searchReady = (controller) =>
        props.onSearchReady?.(props.leafId, controller);
      props.onCwd?.(props.leafId, "/work");
      return () => props.registerHandle?.(props.leafId, null);
    });
    return (
      <button type="button" onClick={() => props.onExit?.(props.leafId, 0)}>
        Exit
      </button>
    );
  },
}));
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

it("routes shell actions to the registered leaf and rechecks focus after looking up its shell", async () => {
  const close = vi.fn();
  const [focused, setFocused] = createSignal(true);
  let capabilities!: PaneCapabilities["terminal"];
  const leaf = { kind: "leaf", id: 12, slotId: null, cwd: "/work" } as const;
  const tab: ComponentProps<
    NonNullable<PaneContentRegistry["terminal"]>
  >["tab"] = {
    kind: "terminal",
    id: 4,
    title: "Shell",
    activeLeafId: leaf.id,
    tree: leaf,
    cwd: null,
    blocks: false,
    cold: false,
    private: false,
    customTitle: null,
  };
  const view = render(() => {
    const feature = createTerminalFeature({
      space: () => undefined,
      spaceId: () => "work",
      environment: () => ({ kind: "local" }),
      close,
      beginEditorNavigation: vi.fn(),
      toggleAssistant: vi.fn(),
    });
    return (
      <feature.Terminal
        kind="terminal"
        tab={tab}
        leaf={leaf}
        visible
        focused={focused()}
        registerCapabilities={(current) => {
          capabilities = current;
          return () => {};
        }}
      />
    );
  });
  flush();
  searchReady(search);
  capabilities.search?.setQuery("abc");
  const count = { query: "abc", current: 1, total: 4 };
  search.onMatches?.(count);
  flush();
  expect(capabilities.search?.matches?.()).toEqual(count);
  expect(search.findNext).toHaveBeenCalledExactlyOnceWith("abc");
  capabilities.search?.setQuery("");
  flush();
  expect(capabilities.search?.matches?.()).toBeUndefined();
  expect(search.clearDecorations).toHaveBeenCalledOnce();
  expect(commands.workspacePane).toHaveBeenCalledWith(4, {
    kind: "setCwd",
    leafId: 12,
    cwd: "/work",
  });

  expect(capabilities.ptyId).toBe(88);
  vi.mocked(ghosttyPtyIdForLeaf).mockReturnValue(88);
  shell.mockResolvedValue("cmd.exe");
  handle.writeAtPrompt.mockResolvedValue(true);
  await capabilities.cd?.("D:/my project");
  expect(handle.writeAtPrompt).toHaveBeenCalledWith('cd /d "D:/my project"\r');
  expect(handle.focus).toHaveBeenCalledOnce();
  const inflight = capabilities.cd?.("D:/later");
  setFocused(false);
  flush();
  await inflight;
  expect(handle.writeAtPrompt).toHaveBeenCalledTimes(1);
  view.getByRole("button", { name: "Exit" }).click();
  expect(close).toHaveBeenCalledWith({ kind: "exitedLeaf", leafId: 12 });
  view.unmount();
  expect(search.onMatches).toBeUndefined();
});

function renderTerminal() {
  const [focused, setFocused] = createSignal(true);
  let capabilities!: PaneCapabilities["terminal"];
  const leaf = { kind: "leaf", id: 12, slotId: null, cwd: "/work" } as const;
  const view = render(() => {
    const feature = createTerminalFeature({
      space: () => undefined,
      spaceId: () => "work",
      environment: () => ({ kind: "local" }),
      close: vi.fn(),
      beginEditorNavigation: vi.fn(),
      toggleAssistant: vi.fn(),
    });
    return (
      <feature.Terminal
        kind="terminal"
        tab={{
          kind: "terminal",
          id: 4,
          title: "Shell",
          activeLeafId: leaf.id,
          tree: leaf,
          cwd: null,
          blocks: false,
          cold: false,
          private: false,
          customTitle: null,
        }}
        leaf={leaf}
        visible
        focused={focused()}
        registerCapabilities={(registered) => {
          capabilities = registered;
          return () => {};
        }}
      />
    );
  });
  flush();
  return {
    view,
    setFocused,
    searchTarget: capabilities.search,
    insert: (text: string) => capabilities.insertCommand?.(text),
  };
}

it("opens during terminal startup and replays only the latest live query once", () => {
  const { searchTarget, view } = renderTerminal();
  expect(searchTarget).toBeDefined();
  searchTarget?.setQuery("ab");
  searchTarget?.setQuery("abc");
  expect(search.findNext).not.toHaveBeenCalled();
  searchReady(search);
  expect(search.findNext).toHaveBeenCalledExactlyOnceWith("abc");
  const replacement = {
    ...search,
    snapshot: () => ({ query: "abc" }),
    findNext: vi.fn(),
  };
  searchReady(replacement);
  expect(search.onMatches).toBeUndefined();
  expect(replacement.findNext).not.toHaveBeenCalled();
  searchTarget?.navigate?.(false);
  expect(replacement.findNext).toHaveBeenCalledExactlyOnceWith("abc");
  searchTarget?.navigate?.(true);
  expect(replacement.findPrevious).toHaveBeenCalledExactlyOnceWith("abc");
  view.unmount();
  expect(replacement.onMatches).toBeUndefined();
});

it("restarts the active query and clears the old count when the terminal starts over", () => {
  const { searchTarget } = renderTerminal();
  searchReady(search);
  searchTarget?.setQuery("ready");
  search.onMatches?.({ query: "ready", current: 2, total: 4 });
  flush();
  expect(searchTarget?.matches?.()).toMatchObject({ current: 2, total: 4 });

  const restarted = { ...search, findNext: vi.fn() };
  searchReady(restarted);
  flush();
  expect(restarted.findNext).toHaveBeenCalledExactlyOnceWith("ready");
  expect(searchTarget?.matches?.()).toBeUndefined();
  expect(search.onMatches).toBeUndefined();
  const fresh = { query: "ready", current: 1, total: 1 };
  restarted.onMatches?.(fresh);
  flush();
  expect(searchTarget?.matches?.()).toEqual(fresh);
});

it("drops a query cleared before the terminal is ready", () => {
  const { searchTarget } = renderTerminal();
  searchTarget?.setQuery("abc");
  searchTarget?.setQuery("");
  searchReady(search);
  expect(search.findNext).not.toHaveBeenCalled();
});

it("recalls plain history at the guarded prompt without appending Enter", async () => {
  const { insert } = renderTerminal();
  handle.writeAtPrompt.mockResolvedValue(true);
  insert("git status");
  expect(handle.writeAtPrompt).toHaveBeenCalledWith(
    "git status",
    expect.any(Function),
  );
  await Promise.resolve();
  expect(handle.focus).toHaveBeenCalledOnce();
});

it("inserts multiline history into the block editor without writing to the PTY", () => {
  const paste = vi.fn();
  blocks.mockReturnValue({ getMode: () => "prompt", paste });
  const { insert } = renderTerminal();
  insert("echo first\necho second");
  expect(blocks).toHaveBeenCalledWith(12);
  expect(paste).toHaveBeenCalledWith("echo first\necho second");
  insert("echo first\x1b[201~");
  expect(paste).toHaveBeenCalledOnce();
  expect(handle.writeAtPrompt).not.toHaveBeenCalled();
});

it("rejects plain history containing control bytes without submitting any part", () => {
  const { insert } = renderTerminal();
  insert("echo first\necho second");
  insert("echo first\recho second");
  insert("echo first\x1b[201~");
  insert("echo first\u0085");
  expect(handle.writeAtPrompt).not.toHaveBeenCalled();
});

it("rechecks focus after a slow prompt guard and ignores an unmounted handle", async () => {
  const { insert, setFocused, view } = renderTerminal();
  let release!: () => void;
  const write = vi.fn();
  handle.writeAtPrompt.mockImplementation(
    (_text, stillFocused) =>
      new Promise<boolean>((resolve) => {
        release = () => {
          if (stillFocused()) write();
          resolve(stillFocused());
        };
      }),
  );
  insert("git status");
  setFocused(false);
  flush();
  release();
  await Promise.resolve();
  expect(write).not.toHaveBeenCalled();
  expect(handle.focus).not.toHaveBeenCalled();
  insert("git status");
  view.unmount();
  insert("git status");
  expect(handle.writeAtPrompt).toHaveBeenCalledOnce();
});

it("reports success only for a command inserted into the prompt", async () => {
  const { insert } = renderTerminal();
  handle.writeAtPrompt.mockResolvedValue(false);
  await expect(insert("git status")).resolves.toBe(false);
  handle.writeAtPrompt.mockResolvedValue(true);
  await expect(insert("git status")).resolves.toBe(true);
  expect(handle.writeAtPrompt).toHaveBeenLastCalledWith(
    "git status",
    expect.any(Function),
  );
  await expect(insert("git status\r")).resolves.toBe(false);
});
