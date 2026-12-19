import { writeClipboardText } from "@/core/textClipboard";
import { afterEach, expect, it, vi } from "vitest";
import { LatestClipboardWrite } from "../../lib/LatestClipboardWrite";
import { readTerminalClipboard } from "../../lib/terminalClipboard";

const native = vi.hoisted(() => ({
  readText: vi.fn<() => Promise<string>>(),
  writeText: vi.fn<(text: string) => Promise<void>>(),
}));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => native);

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetAllMocks();
});

it("keeps one in-flight clipboard write and only the latest pending value", async () => {
  let complete: (() => void) | undefined;
  const write = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        complete = resolve;
      }),
  );
  const queue = new LatestClipboardWrite(write);
  queue.enqueue("first");
  await Promise.resolve();
  for (let index = 0; index < 1000; index++) queue.enqueue(String(index));
  expect(write).toHaveBeenCalledOnce();
  complete?.();
  await Promise.resolve();
  expect(write.mock.calls).toEqual([["first"], ["999"]]);
  complete?.();
  await Promise.resolve();
});
it("coalesces a parser burst and recovers from clipboard rejection", async () => {
  const write = vi
    .fn<(text: string) => Promise<void>>()
    .mockRejectedValueOnce(new Error("denied"))
    .mockResolvedValue(undefined);
  const queue = new LatestClipboardWrite(write);
  queue.enqueue("old");
  queue.enqueue("new");
  await Promise.resolve();
  await Promise.resolve();
  expect(write).toHaveBeenCalledWith("new");
  queue.enqueue("recovered");
  await Promise.resolve();
  expect(write).toHaveBeenLastCalledWith("recovered");
});

it.each(["before drain", "during write", "after selection"])(
  "keeps program copies in order with manual selection (%s)",
  async (timing) => {
    vi.stubGlobal("isTauri", true);
    let release!: () => void;
    const hold = new Promise<void>((resolve) => {
      release = resolve;
    });
    let text = "old";
    native.readText.mockImplementation(async () => text);
    native.writeText.mockImplementation(async (value) => {
      if (value === "running") await hold;
      text = value;
    });
    const queue = new LatestClipboardWrite(writeClipboardText);
    if (timing !== "before drain") {
      queue.enqueue("running");
      await Promise.resolve();
    }
    queue.enqueue("older output");
    const selection = writeClipboardText("my selection");
    const paste = readTerminalClipboard();
    if (timing === "after selection") queue.enqueue("newer output");
    release();
    await selection;
    await expect(paste).resolves.toBe("my selection");
    const last = timing === "after selection" ? "newer output" : "my selection";
    await expect(readTerminalClipboard()).resolves.toBe(last);
    expect(native.writeText).not.toHaveBeenCalledWith("older output");
  },
);
