import { commands, type SpaceView_Serialize } from "@/core/commands";
import type { PaneContentRegistry } from "@/features/panes/PaneContent";
import type { PaneCapabilities } from "@/features/panes/paneRuntime";
import {
  ghosttyPtyIdForLeaf,
  pasteIntoGhosttySession,
} from "@/features/terminal/ghostty/ghosttySession";
import { cleanup, render } from "@solidjs/testing-library";
import {
  type ComponentProps,
  createRoot,
  createSignal,
  flush,
  onSettled,
} from "solid-js";
import { afterEach, expect, it, onTestFinished, vi } from "vitest";
import type { TerminalPane } from "../TerminalPane";
import { createTerminalFeature } from "../terminalFeature";

const { handle, search, shell, blocks } = vi.hoisted(() => ({
  handle: {
    focus: vi.fn(),
    writeAtPrompt: vi.fn(),
    atEnd: vi.fn(),
    toEnd: vi.fn(),
    getSelection: vi.fn(),
  },
  search: {
    findNext: vi.fn(),
    findPrevious: vi.fn(),
    clearDecorations: vi.fn(),
  },
  shell: vi.fn(),
  blocks: vi.fn(),
}));
vi.mock("../launchAgentGroup", () => ({
  createAgentGroupLauncher: () => vi.fn(),
}));
vi.mock("@/core/commands", () => ({
  commands: { ptySessionShell: shell, workspacePane: vi.fn(async () => null) },
}));
const pasteNow = (insert: () => void) => insert();
vi.mock("@/features/terminal/ghostty/ghosttySession", () => ({
  ghosttyPtyIdForLeaf: vi.fn(),
  ghosttyDropTarget: vi.fn(() => pasteNow),
  pasteIntoGhosttySession: vi.fn(),
  clearGhosttySession: vi.fn(),
  disposeGhosttySession: vi.fn(),
}));
vi.mock("@/features/terminal/ghostty/blockSessionRegistry", () => ({
  ghosttyBlocks: blocks,
}));
vi.mock("../TerminalPane", () => ({
  TerminalPane(props: ComponentProps<typeof TerminalPane>) {
    onSettled(() => {
      props.registerHandle?.(props.leafId, handle);
      props.onPty?.(88);
      props.onSearchReady?.(props.leafId, search);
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
  capabilities.search?.setQuery("abc");
  expect(search.findNext).toHaveBeenCalledWith(
    "abc",
    expect.objectContaining({ incremental: true }),
  );
  capabilities.search?.setQuery("");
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
});

it.each([
  "stable",
  "focus",
  "tab",
  "space",
  "distro",
  "other card",
  "local card",
  "leave card",
])(
  "delivers a drop to an unfocused split only while its context stays stable (%s)",
  async (change) => {
    let spaceId = "work";
    let distro = "Team A";
    const tab: Extract<
      SpaceView_Serialize["tabs"][number],
      { kind: "terminal" }
    > = {
      kind: "terminal",
      id: 4,
      title: "Shell",
      activeLeafId: 12,
      tree: {
        kind: "split",
        id: 11,
        dir: "row",
        ratios: [0.5, 0.5],
        children: [
          { kind: "leaf", id: 12, slotId: null, cwd: null },
          { kind: "leaf", id: 13, slotId: null, cwd: null },
        ],
      },
      cwd: null,
      blocks: false,
      cold: false,
      private: false,
      customTitle: null,
    };
    const second = change.endsWith("card");
    const space: SpaceView_Serialize = {
      activeTabId: second ? 5 : 4,
      tabs: [
        tab,
        {
          ...tab,
          id: 5,
          activeLeafId: 15,
          tree: { kind: "leaf", id: 15, slotId: null, cwd: null },
        },
      ],
      tabMru: second ? [5, 4] : [4, 5],
    };
    const pane = document.body.appendChild(document.createElement("div"));
    pane.dataset.terminalDropLeaf = "13";
    Object.defineProperty(document, "elementFromPoint", {
      configurable: true,
      value: () => pane,
    });
    const drop = createRoot((dispose) => {
      onTestFinished(() => {
        dispose();
        pane.remove();
        Reflect.deleteProperty(document, "elementFromPoint");
      });
      return createTerminalFeature({
        space: () => space,
        spaceId: () => spaceId,
        environment: () =>
          change === "local card" ? { kind: "local" } : { kind: "wsl", distro },
        close: vi.fn(),
        beginEditorNavigation: vi.fn(),
        toggleAssistant: vi.fn(),
      }).pathDrop;
    });
    vi.mocked(ghosttyPtyIdForLeaf).mockReturnValue(88);
    shell.mockResolvedValue("bash");
    expect(drop.dropPath(["/tmp/file"], 1, 2)).toBe(true);
    if (change === "focus") tab.activeLeafId = 13;
    if (change === "tab") space.activeTabId = 5;
    if (change === "leave card") space.activeTabId = 4;
    if (change === "space") spaceId = "second";
    if (change === "distro") distro = "Team B";
    await Promise.resolve();
    expect(shell).toHaveBeenCalledExactlyOnceWith(88);
    if (
      change === "stable" ||
      change === "other card" ||
      change === "local card"
    )
      expect(pasteIntoGhosttySession).toHaveBeenCalledExactlyOnceWith(
        13,
        "/tmp/file ",
      );
    else expect(pasteIntoGhosttySession).not.toHaveBeenCalled();
  },
);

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
    insert: (text: string) => capabilities.insertCommand?.(text),
  };
}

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
