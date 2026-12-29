import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { readTerminalClipboard } from "../lib/terminalClipboard";
import TerminalBlockOverlay from "../TerminalBlockOverlay";

const mocks = vi.hoisted(() => {
  const block = {
    id: "block",
    running: false,
    command: "ls",
    canRerun: true,
    cwd: "/project",
    exitCode: 0,
    ok: true,
    startedAt: 1000,
    finishedAt: 3000,
    top: 20,
    bottom: 125,
    headerTop: 0,
  };
  return {
    copy: vi.fn().mockResolvedValue(undefined),
    read: vi.fn().mockResolvedValue("old clipboard"),
    error: vi.fn(),
    success: vi.fn(),
    submit: vi.fn(),
    state: {
      subscribeViewport: () => () => {},
      subscribeMode: () => () => {},
      subscribeContent: () => () => {},
      getMode: () => "prompt",
      focus: vi.fn(),
      watermark: () => "hidden",
      controller: {
        visibleBlocks: vi.fn(() => ({
          blocks: [block],
          sticky: null,
          generation: 0,
        })),
        readOutputById: vi.fn().mockResolvedValue("foo\nbar"),
        searchBlock: vi.fn(),
        revealMatch: vi.fn(),
        clearSearch: vi.fn(),
      },
    },
  };
});

vi.mock("@/features/terminal/ghostty/ghosttyBlockSessions", () => ({
  ensureGhosttyBlocks: () => mocks.state,
}));
vi.mock("@/features/terminal/ghostty/ghosttySession", () => ({
  ghosttyBlockCellHeight: () => 18,
  submitToGhosttySession: mocks.submit,
}));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({
  writeText: mocks.copy,
  readText: mocks.read,
}));
vi.mock("@/core/state", () => ({ useTopic: () => ({}) }));
vi.mock("@/ui/toast", () => ({
  toast: { success: mocks.success, error: mocks.error },
}));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true }));
vi.mock("@tauri-apps/api/path", () => ({
  homeDir: () => Promise.resolve("/home/test"),
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

async function chooseAction(label: string) {
  fireEvent.click(screen.getByRole("button", { name: "Block actions" }));
  flush();
  fireEvent.click(await screen.findByRole("menuitem", { name: label }));
  flush();
}

it.each([
  [1_150, "1.2s"],
  [9_950, "10s"],
  [59_499, "59s"],
  [59_500, "1m"],
  [119_600, "2m"],
  [3_599_499, "59m 59s"],
  [3_599_500, "1h"],
  [7_169_999, "1h 59m"],
  [7_170_000, "2h"],
])("shows a %i ms command as %s", (duration, label) => {
  const { visibleBlocks } = mocks.state.controller;
  const viewport = visibleBlocks();
  const block = viewport.blocks[0];
  visibleBlocks.mockReturnValueOnce({
    ...viewport,
    blocks: [{ ...block, finishedAt: block.startedAt + duration }],
  });
  render(() => <TerminalBlockOverlay leafId={7} visible />);
  flush();
  expect(screen.getByText(label)).toBeDefined();
});

it("copies command and native output, restores prompt focus, and forwards attachments", async () => {
  const onAttachToChat = vi.fn();
  render(() => (
    <TerminalBlockOverlay leafId={7} visible onAttachToChat={onAttachToChat} />
  ));
  flush();

  await chooseAction("Copy command and output");
  await waitFor(() =>
    expect(mocks.copy).toHaveBeenCalledWith("$ ls\nfoo\nbar"),
  );
  expect(mocks.state.focus).toHaveBeenCalledOnce();

  await chooseAction("Ask Terax about this");
  await waitFor(() =>
    expect(onAttachToChat).toHaveBeenCalledWith("$ ls\nfoo\nbar"),
  );

  fireEvent.click(screen.getByRole("button", { name: "Block actions" }));
  flush();
  fireEvent.keyDown(
    await screen.findByRole("menuitem", { name: "Run again" }),
    {
      key: "Escape",
    },
  );
  flush();
  expect(screen.queryByRole("menu")).toBeNull();
  expect(mocks.state.focus).toHaveBeenCalledTimes(3);

  await chooseAction("Run again");
  expect(mocks.submit).toHaveBeenCalledWith(7, "ls");
});

it.each([
  ["Copy output", "result"],
  ["Copy command and output", "$ ls\nresult"],
])(
  "reserves %s before an immediate paste and a later copy",
  async (label, text) => {
    let finish!: (value: string) => void;
    mocks.state.controller.readOutputById.mockReturnValueOnce(
      new Promise<string>((resolve) => {
        finish = resolve;
      }),
    );
    render(() => <TerminalBlockOverlay leafId={7} visible />);
    flush();
    await chooseAction(label);
    const first = readTerminalClipboard();
    await chooseAction("Copy command");
    const second = readTerminalClipboard();
    finish("result");
    await expect(first).resolves.toBe(text);
    await expect(second).resolves.toBe("ls");
    expect(mocks.copy.mock.calls).toEqual([[text], ["ls"]]);
    expect(mocks.read).not.toHaveBeenCalled();
  },
);

it("preserves the clipboard when a block disappears during the read", async () => {
  let finish!: () => void;
  mocks.state.controller.readOutputById.mockReturnValueOnce(
    new Promise<null>((resolve) => {
      finish = () => resolve(null);
    }),
  );
  render(() => <TerminalBlockOverlay leafId={7} visible />);
  flush();
  await chooseAction("Copy command and output");
  const paste = readTerminalClipboard();
  finish();
  await expect(paste).resolves.toBeNull();
  expect(mocks.copy).not.toHaveBeenCalled();
  expect(mocks.read).not.toHaveBeenCalled();
  expect(mocks.error).toHaveBeenCalledOnce();
  await chooseAction("Copy command");
  await waitFor(() => expect(mocks.copy).toHaveBeenCalledWith("ls"));
});

it("keeps an empty output from erasing the clipboard but can copy its command", async () => {
  mocks.state.controller.readOutputById
    .mockReturnValueOnce("")
    .mockReturnValueOnce("");
  render(() => <TerminalBlockOverlay leafId={7} visible />);
  flush();
  await chooseAction("Copy output");
  await waitFor(() => expect(mocks.error).toHaveBeenCalledOnce());
  expect(mocks.copy).not.toHaveBeenCalled();
  await chooseAction("Copy command and output");
  await waitFor(() =>
    expect(mocks.copy).toHaveBeenCalledExactlyOnceWith("$ ls\n"),
  );
});

it("only confirms a successful clipboard write", async () => {
  mocks.copy.mockRejectedValueOnce(new Error("busy"));
  render(() => <TerminalBlockOverlay leafId={7} visible />);
  flush();
  await chooseAction("Copy command");
  await waitFor(() => expect(mocks.error).toHaveBeenCalledOnce());
  expect(mocks.success).not.toHaveBeenCalled();
  await chooseAction("Copy command");
  await waitFor(() =>
    expect(mocks.success).toHaveBeenCalledExactlyOnceWith("Command copied"),
  );
});

it("says when a block has no match, and nothing before a search", async () => {
  mocks.state.controller.searchBlock.mockResolvedValueOnce([]);
  render(() => <TerminalBlockOverlay leafId={8} visible />);
  flush();
  await chooseAction("Find in block");
  expect(screen.queryByText("No matches")).toBeNull();
  fireEvent.input(screen.getByRole("textbox", { name: "Find in block" }), {
    target: { value: "zzz" },
  });
  expect(await screen.findByText("No matches")).toBeDefined();
});

it("cancels replaced block searches, wraps match navigation, and clears on Escape", async () => {
  const controller = mocks.state.controller;
  const stale = { line: 10, col: 0, len: 5 };
  const first = { line: 20, col: 1, len: 2 };
  const last = { line: 25, col: 4, len: 2 };
  let resolveStale: (() => void) | undefined;
  controller.searchBlock
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveStale = () => resolve([stale]);
        }),
    )
    .mockResolvedValueOnce([first, last]);
  render(() => <TerminalBlockOverlay leafId={8} visible />);
  flush();
  await chooseAction("Find in block");
  const input = screen.getByRole("textbox", { name: "Find in block" });
  expect(document.activeElement).toBe(input);
  fireEvent.input(input, { target: { value: "old" } });
  fireEvent.input(input, { target: { value: "new" } });
  expect(controller.searchBlock.mock.calls[0][2].aborted).toBe(true);
  resolveStale?.();

  await waitFor(() =>
    expect(controller.revealMatch).toHaveBeenCalledWith(first),
  );
  expect(controller.revealMatch).not.toHaveBeenCalledWith(stale);
  fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
  flush();
  expect(controller.revealMatch).toHaveBeenLastCalledWith(last);
  expect(screen.getByText("2/2")).toBeDefined();
  fireEvent.keyDown(input, { key: "Escape" });
  flush();
  expect(screen.queryByRole("textbox", { name: "Find in block" })).toBeNull();
  expect(controller.clearSearch).toHaveBeenCalledTimes(4);
});
