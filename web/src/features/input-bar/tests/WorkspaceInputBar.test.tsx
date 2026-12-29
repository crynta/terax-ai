import { commands, type Tab } from "@/core/commands";
import {
  activeTerminalCwd,
  WorkspaceInputBar,
} from "@/features/input-bar/WorkspaceInputBar";
import { cleanup, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@/core/commands", () => ({
  commands: {
    ptyShellName: vi.fn().mockResolvedValue("zsh"),
    ptySessionShell: vi.fn(),
  },
}));
vi.mock("@tauri-apps/plugin-os", () => ({ platform: () => "macos" }));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

it("keeps a block tab footer open and renders live OS, directory, branch and shell chips", async () => {
  const [branch, setBranch] = createSignal("main");
  const { getByText, getByTitle, container } = render(() => (
    <WorkspaceInputBar
      native
      block
      terminal
      cwd="/Users/dev/project"
      home="/Users/dev"
      branch={branch()}
      focused
    />
  ));
  expect(
    container.querySelector("[data-input-bar]")?.getAttribute("data-state"),
  ).toBe("open");
  expect(getByTitle("macOS").querySelector("svg")).toBeTruthy();
  expect(getByTitle("/Users/dev/project").textContent).toBe("~/project");
  expect(getByTitle("Branch: main")).toBeTruthy();
  await vi.waitFor(() => expect(getByText("zsh")).toBeTruthy());
  setBranch("feature/test");
  flush();
  expect(getByTitle("Branch: feature/test")).toBeTruthy();
  expect(commands.ptyShellName).toHaveBeenCalledOnce();
});

it("updates the shell component without remounting it for leaf changes", () => {
  const [leaf, setLeaf] = createSignal(2);
  const [ready, setReady] = createSignal(false);
  const Pending = (p: { leafId: number }) => <span>Loading {p.leafId}</span>;
  const Shell = (p: { leafId: number }) => (
    <input aria-label="Shell" data-leaf={p.leafId} />
  );
  const ui = render(() => (
    <WorkspaceInputBar
      native={false}
      block
      terminal
      leafId={leaf()}
      prompt={ready() ? Shell : Pending}
      cwd={null}
      home={null}
      focused
    />
  ));
  expect(ui.getByText("Loading 2")).toBeTruthy();
  setReady(true);
  flush();
  expect(ui.queryByText("Loading 2")).toBeNull();
  const input = ui.getByLabelText("Shell");
  input.focus();
  setLeaf(3);
  flush();
  expect(ui.getByLabelText("Shell")).toBe(input);
  expect(input.getAttribute("data-leaf")).toBe("3");
  expect(document.activeElement).toBe(input);
});

it("resolves cwd from a focused nested leaf and falls back to tab cwd", () => {
  const terminal: Tab = {
    id: 1,
    title: "Terminal",
    kind: "terminal",
    cold: false,
    cwd: "/repo",
    activeLeafId: 2,
    blocks: true,
    private: false,
    tree: {
      kind: "split",
      id: 3,
      dir: "row",
      ratios: [0.5, 0.5],
      children: [
        { kind: "leaf", id: 4 },
        {
          kind: "split",
          id: 5,
          dir: "col",
          ratios: [0.5, 0.5],
          children: [
            { kind: "leaf", id: 2, cwd: "/repo/src" },
            { kind: "leaf", id: 6 },
          ],
        },
      ],
    },
  };
  expect(activeTerminalCwd(terminal)).toBe("/repo/src");
  expect(activeTerminalCwd({ ...terminal, activeLeafId: 6 })).toBe("/repo");
  expect(activeTerminalCwd(undefined)).toBeNull();
});

it("folds away outside a block tab, but keeps what was typed", () => {
  const [block, setBlock] = createSignal(false);
  const [focused, setFocused] = createSignal(true);
  const ui = render(() => (
    <WorkspaceInputBar
      native={false}
      block={block()}
      focused={focused()}
      terminal
      leafId={2}
      prompt={(p) => (
        <input aria-label="Shell prompt" data-focused={String(p.focused)} />
      )}
      cwd={null}
      home={null}
    />
  ));
  const bar = () => ui.container.querySelector("[data-input-bar]");
  expect(bar()).toBeNull();
  setBlock(true);
  flush();
  const prompt = ui.getByLabelText("Shell prompt");
  expect(bar()?.getAttribute("data-state")).toBe("open");
  expect(prompt.getAttribute("data-focused")).toBe("true");
  setFocused(false);
  flush();
  expect(prompt.getAttribute("data-focused")).toBe("false");
  setBlock(false);
  flush();
  expect(bar()?.getAttribute("data-state")).toBe("closed");
  expect(bar()?.hasAttribute("inert")).toBe(true);
});

it("tracks late terminal startup, replacement and the active pane", async () => {
  const [pty, setPty] = createSignal<number>();
  const [leaf, setLeaf] = createSignal(1);
  let finish!: (name: string) => void;
  vi.mocked(commands.ptySessionShell)
    .mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve;
      }),
    )
    .mockResolvedValueOnce("/usr/bin/fish")
    .mockResolvedValueOnce("C:\\Windows\\pwsh.exe");
  const view = render(() => (
    <WorkspaceInputBar
      native
      terminal
      block
      leafId={leaf()}
      ptyId={pty()}
      cwd={null}
      home={null}
      focused
    />
  ));
  flush();
  expect(commands.ptySessionShell).not.toHaveBeenCalled();
  expect(commands.ptyShellName).not.toHaveBeenCalled();
  setPty(88);
  flush();
  setPty(89);
  flush();
  await view.findByText("fish");
  finish("/bin/bash");
  await Promise.resolve();
  flush();
  expect(view.queryByText("bash")).toBeNull();
  expect(view.getByText("fish")).toBeDefined();
  setLeaf(2);
  setPty(90);
  flush();
  await view.findByText("pwsh");
  expect(vi.mocked(commands.ptySessionShell).mock.calls).toEqual([
    [88],
    [89],
    [90],
  ]);
  setPty(undefined);
  flush();
  expect(view.queryByText("pwsh")).toBeNull();
});
