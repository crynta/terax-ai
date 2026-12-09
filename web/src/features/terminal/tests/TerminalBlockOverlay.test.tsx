import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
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
    submit: vi.fn(),
    state: {
      subscribeViewport: () => () => {},
      subscribeMode: () => () => {},
      subscribeContent: () => () => {},
      getMode: () => "prompt",
      focus: vi.fn(),
      watermark: () => "hidden",
      controller: {
        visibleBlocks: () => ({ blocks: [block], sticky: null, generation: 0 }),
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
vi.mock("@/features/terminal/lib/terminalClipboard", () => ({
  writeTerminalClipboard: mocks.copy,
}));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => false }));
vi.mock("@tauri-apps/api/path", () => ({
  homeDir: () => Promise.resolve("/home/test"),
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

function chooseAction(label: string) {
  fireEvent.pointerDown(screen.getByRole("button", { name: "Block actions" }), {
    button: 0,
    pointerType: "mouse",
  });
  flush();
  fireEvent.keyDown(screen.getByRole("menuitem", { name: label }), {
    key: "Enter",
  });
  flush();
}

it("copies command and native output, restores prompt focus, and forwards attachments", async () => {
  const onAttachToChat = vi.fn();
  render(() => (
    <TerminalBlockOverlay leafId={7} visible onAttachToChat={onAttachToChat} />
  ));
  flush();

  chooseAction("Copy command and output");
  await waitFor(() =>
    expect(mocks.copy).toHaveBeenCalledWith("$ ls\nfoo\nbar"),
  );
  await waitFor(() => expect(mocks.state.focus).toHaveBeenCalledOnce());

  chooseAction("Attach to AI chat");
  await waitFor(() =>
    expect(onAttachToChat).toHaveBeenCalledWith("$ ls\nfoo\nbar"),
  );

  await waitFor(() => expect(mocks.state.focus).toHaveBeenCalledTimes(2));
  fireEvent.pointerDown(screen.getByRole("button", { name: "Block actions" }), {
    button: 0,
    pointerType: "mouse",
  });
  flush();
  fireEvent.keyDown(screen.getByRole("menuitem", { name: "Run again" }), {
    key: "Escape",
  });
  flush();
  await vi.waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  await waitFor(() => expect(mocks.state.focus).toHaveBeenCalledTimes(3));

  chooseAction("Run again");
  await waitFor(() => expect(mocks.submit).toHaveBeenCalledWith(7, "ls"));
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
  chooseAction("Find in block");
  const input = await screen.findByRole("textbox", { name: "Find in block" });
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
