import { commands } from "@/core/commands";
import type { PaneContentRegistry } from "@/features/panes/PaneContent";
import type { PaneCapabilities } from "@/features/panes/paneRuntime";
import { cleanup, render } from "@solidjs/testing-library";
import { ghosttyPtyIdForLeaf } from "@shared/modules/terminal/ghostty/ghosttySession";
import { createSignal, flush, onSettled, type ComponentProps } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import type { TerminalPane } from "../TerminalPane";
import { createTerminalFeature } from "../terminalFeature";

const { handle, search, drop, shell } = vi.hoisted(() => ({
  handle: {
    focus: vi.fn(),
    write: vi.fn(),
    writeAtPrompt: vi.fn(),
    getSelection: vi.fn(),
    getBuffer: vi.fn(),
    getBufferAsync: vi.fn(),
  },
  search: {
    findNext: vi.fn(),
    findPrevious: vi.fn(),
    clearDecorations: vi.fn(),
  },
  shell: vi.fn(),
  drop: { target: () => null },
}));
vi.mock("../launchAgentGroup", () => ({
  createAgentGroupLauncher: () => vi.fn(),
}));
vi.mock("../terminalFileDrop", () => ({ createTerminalFileDrop: () => drop }));
vi.mock("@/core/commands", () => ({
  commands: { ptySessionShell: shell, workspacePane: vi.fn(async () => null) },
}));
vi.mock("@shared/modules/terminal/ghostty/ghosttySession", () => ({
  ghosttyPtyIdForLeaf: vi.fn(),
  clearGhosttySession: vi.fn(),
  disposeGhosttySession: vi.fn(),
}));
vi.mock("../TerminalPane", () => ({
  TerminalPane(props: ComponentProps<typeof TerminalPane>) {
    onSettled(() => {
      props.registerHandle?.(props.leafId, handle);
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
