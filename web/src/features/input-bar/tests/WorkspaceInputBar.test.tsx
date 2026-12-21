import { commands, type Tab } from "@/core/commands";
import {
  activeTerminalCwd,
  WorkspaceInputBar,
} from "@/features/input-bar/WorkspaceInputBar";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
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

it("dismisses the provider banner locally and keeps Escape available to the terminal", () => {
  const close = vi.fn();
  const connect = vi.fn();
  const [visible, setVisible] = createSignal(true);
  const [loading, setLoading] = createSignal(true);
  const ui = render(() => (
    <WorkspaceInputBar
      native={false}
      block={false}
      terminal
      cwd="/repo"
      home="/home/dev"
      assistantVisible={visible()}
      providerConfigured={false}
      providersLoading={loading()}
      onMode={close}
      onConnect={connect}
    />
  ));
  expect(ui.queryByText("Connect provider")).toBeNull();
  setLoading(false);
  flush();
  const button = ui.getByRole("button", { name: "Connect provider" });
  fireEvent.click(button);
  expect(connect).toHaveBeenCalledOnce();
  fireEvent.keyDown(document.body, { key: "Escape" });
  fireEvent.keyDown(button, { key: "Escape", isComposing: true });
  expect(close).not.toHaveBeenCalled();
  expect(fireEvent.keyDown(button, { key: "Escape" })).toBe(false);
  fireEvent.click(ui.getByRole("button", { name: "Close AI panel" }));
  expect(close.mock.calls).toEqual([["shell"], ["shell"]]);
  setVisible(false);
  flush();
  expect(
    ui.container
      .querySelector("[data-ai-input-bar]")
      ?.getAttribute("data-state"),
  ).toBe("closed");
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
      assistantVisible={false}
      onMode={() => {}}
    />
  ));
  expect(
    container.querySelector("[data-ai-input-bar]")?.getAttribute("data-state"),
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

it("reveals a compact composer, focuses it, and keeps it mounted when closed", async () => {
  const [assistant, setAssistant] = createSignal(false);
  const chat = vi.fn((props: { visible: boolean }) => (
    <textarea aria-label="Prompt" disabled={!props.visible} />
  ));
  const { container, getByRole, getByLabelText } = render(() => (
    <>
      <button type="button" onClick={() => setAssistant((value) => !value)}>
        Open AI agent
      </button>
      <WorkspaceInputBar
        native={false}
        block={false}
        terminal={false}
        cwd={null}
        home={null}
        assistantVisible={assistant()}
        onMode={() => {}}
        registry={{ chat }}
      />
    </>
  ));
  const trigger = getByRole("button", { name: "Open AI agent" });
  expect(container.querySelector("[data-ai-input-bar]")).toBeNull();
  fireEvent.click(trigger);
  flush();
  const prompt = getByLabelText("Prompt") as HTMLTextAreaElement;
  await vi.waitFor(() => expect(document.activeElement).toBe(prompt));
  fireEvent.input(prompt, { target: { value: "draft" } });
  fireEvent.click(trigger);
  flush();
  const bar = container.querySelector("[data-ai-input-bar]");
  expect(bar?.getAttribute("data-state")).toBe("closed");
  expect(bar?.hasAttribute("inert")).toBe(true);
  expect(prompt.disabled).toBe(true);
  fireEvent.click(trigger);
  flush();
  expect(getByRole("textbox", { name: "Prompt" })).toBe(prompt);
  expect(prompt.value).toBe("draft");
  expect(chat).toHaveBeenCalledOnce();
  expect(commands.ptyShellName).not.toHaveBeenCalled();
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
      assistantVisible={false}
      onMode={vi.fn()}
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

it("switches between Shell and AI in a block tab via visible controls", () => {
  const [assistant, setAssistant] = createSignal(false);
  const { getByRole, queryByRole } = render(() => (
    <WorkspaceInputBar
      native={false}
      block
      terminal
      cwd={null}
      home={null}
      assistantVisible={assistant()}
      onMode={(mode) => setAssistant(mode === "ai")}
      registry={{ chat: () => <textarea aria-label="Composer" /> }}
    />
  ));
  const shell = getByRole("button", { name: "Shell" });
  const ai = getByRole("button", { name: "AI" });
  expect(shell.getAttribute("aria-pressed")).toBe("true");
  fireEvent.click(ai);
  flush();
  expect(ai.getAttribute("aria-pressed")).toBe("true");
  expect(getByRole("textbox", { name: "Composer" })).toBeTruthy();
  fireEvent.click(shell);
  flush();
  expect(shell.getAttribute("aria-pressed")).toBe("true");
  expect(queryByRole("textbox", { name: "Composer" })).toBeNull();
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

it("keeps the block shell prompt active when an AI action opens provider settings", () => {
  const ui = render(() => (
    <WorkspaceInputBar
      native={false}
      block
      terminal
      leafId={2}
      prompt={(p) => <input aria-label="Shell prompt" disabled={!p.focused} />}
      cwd={null}
      home={null}
      assistantVisible
      providerConfigured={false}
      onMode={vi.fn()}
    />
  ));
  expect(
    (ui.getByRole("textbox", { name: "Shell prompt" }) as HTMLInputElement)
      .disabled,
  ).toBe(false);
  expect(ui.queryByRole("button", { name: "AI" })).toBeNull();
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
      assistantVisible={false}
      onMode={vi.fn()}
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
  expect(vi.mocked(commands.ptySessionShell).mock.calls).toEqual([[88], [89], [90]]);
  setPty(undefined);
  flush();
  expect(view.queryByText("pwsh")).toBeNull();
});
