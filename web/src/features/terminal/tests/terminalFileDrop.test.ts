import { createRoot, flush } from "solid-js";
import { expect, it, vi } from "vitest";
import { createTerminalFileDrop } from "../terminalFileDrop";

const mocks = vi.hoisted(() => ({
  ptySessionShell: vi.fn(),
  ptyForLeaf: vi.fn(),
  paste: vi.fn(),
}));
vi.mock("@/core/commands", () => ({ commands: mocks }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => false }));
vi.mock("@shared/modules/terminal/ghostty/ghosttySession", () => ({
  ghosttyPtyIdForLeaf: mocks.ptyForLeaf,
  pasteIntoGhosttySession: mocks.paste,
}));

it("targets only terminal leaves, quotes paths for the live shell and drops obsolete results", async () => {
  const pane = document.createElement("div");
  pane.dataset.terminalDropLeaf = "7";
  const nested = pane.appendChild(document.createElement("div"));
  document.body.append(pane);
  const point = vi.fn().mockReturnValue(nested);
  Object.defineProperty(document, "elementFromPoint", {
    configurable: true,
    value: point,
  });
  mocks.ptyForLeaf.mockReturnValue(13);
  mocks.ptySessionShell.mockResolvedValue("/bin/zsh");
  const drop = createRoot((dispose) => ({
    dispose,
    ...createTerminalFileDrop(),
  }));
  try {
    expect(drop.updateTarget(1, 2)).toBe(true);
    flush();
    expect(drop.target()).toBe(7);
    expect(drop.dropPath(["/tmp/Some File"], 1, 2)).toBe(true);
    flush();
    expect(drop.target()).toBeNull();
    await Promise.resolve();
    expect(mocks.ptySessionShell).toHaveBeenCalledWith(13);
    expect(mocks.paste).toHaveBeenCalledExactlyOnceWith(7, "'/tmp/Some File' ");

    expect(drop.dropPath(["/tmp/late"], 1, 2)).toBe(true);
    mocks.ptyForLeaf.mockReturnValue(14);
    await Promise.resolve();
    expect(mocks.paste).toHaveBeenCalledOnce();
    point.mockReturnValue(document.body);
    expect(drop.dropPath(["/tmp/outside"], 1, 2)).toBe(false);
  } finally {
    drop.dispose();
    pane.remove();
    Reflect.deleteProperty(document, "elementFromPoint");
  }
});
