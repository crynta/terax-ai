import { commands, type Tab_Serialize } from "@/core/commands";
import {
  createEditorOpener,
  openPinnedEditor,
} from "@/features/panes/openEditor";
import { createRoot, createSignal, flush } from "solid-js";
import { expect, it, vi } from "vitest";

vi.mock("@/core/commands", () => ({
  commands: {
    workspaceCommand: vi.fn(),
    paletteRecordRecentFile: vi.fn(async () => null),
  },
}));
const editor = (id: number, path: string): Tab_Serialize => ({
  id,
  kind: "editor",
  path,
  title: path,
  cold: false,
  dirty: false,
  preview: false,
  overrideLanguage: null,
});

it("records opens after success and delivers a location once its matching editor is mounted", async () => {
  const [tab, setTab] = createSignal(editor(1, "/work/source"));
  const [mounted, setMounted] = createSignal(false);
  const jumpTo = vi.fn();
  const [open, dispose] = createRoot(
    (dispose) =>
      [
        createEditorOpener({
          active: tab,
          editor: () => (mounted() ? { jumpTo } : undefined),
          spaceId: () => "a",
          root: () => "/work",
          env: () => ({ kind: "wsl", distro: "Debian" }),
        }),
        dispose,
      ] as const,
  );
  try {
    vi.mocked(commands.workspaceCommand).mockRejectedValueOnce(
      new Error("closed"),
    );
    await expect(open("/work/missing", 7)).rejects.toThrow("closed");
    expect(commands.paletteRecordRecentFile).not.toHaveBeenCalled();
    vi.mocked(commands.workspaceCommand).mockResolvedValue(2);
    await open("/work/result", 3, 8);
    await vi.dynamicImportSettled();
    expect(commands.paletteRecordRecentFile).toHaveBeenCalledExactlyOnceWith(
      "/work",
      "/work/result",
      { kind: "wsl", distro: "Debian" },
    );
    setTab(editor(2, "/work/result"));
    flush();
    expect(jumpTo).not.toHaveBeenCalled();
    setMounted(true);
    flush();
    expect(jumpTo).toHaveBeenCalledExactlyOnceWith(3, 8);

    let finish!: (id: number) => void;
    vi.mocked(commands.workspaceCommand).mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve;
      }),
    );
    const older = open("/work/other", 20);
    setTab(editor(3, "/work/other"));
    flush();
    setTab(editor(2, "/work/result"));
    flush();
    finish(3);
    await older;
    setTab(editor(3, "/work/other"));
    flush();
    expect(jumpTo).toHaveBeenCalledTimes(1);
  } finally {
    dispose();
  }
});

it("keeps protected file paths and roots out of recent files without blocking opens", async () => {
  vi.mocked(commands.paletteRecordRecentFile).mockClear();
  const env = { kind: "local" } as const;
  for (const [root, path] of [
    ["/work", "/work/.env.local"],
    ["/work", "/work/.ssh/config"],
    ["/work/.ssh", "/work/notes.txt"],
  ]) {
    vi.mocked(commands.workspaceCommand).mockResolvedValueOnce(2);
    expect(await openPinnedEditor("a", root, env, path)).toBe(2);
    expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
      kind: "openTab",
      spaceId: "a",
      activate: true,
      tab: { kind: "editor", path, pin: true },
    });
  }
  await vi.dynamicImportSettled();
  expect(commands.paletteRecordRecentFile).not.toHaveBeenCalled();
});

it("delivers a Windows jump only to the matching path and committed tab ID", async () => {
  const [active, setActive] = createSignal(editor(1, "D:\\project\\source.ts"));
  const jumpTo = vi.fn();
  const [open, dispose] = createRoot(
    (dispose) =>
      [
        createEditorOpener({
          active,
          editor: () => ({ jumpTo }),
          spaceId: () => "a",
          root: () => "D:\\project",
          env: () => ({ kind: "local" }),
        }),
        dispose,
      ] as const,
  );
  try {
    vi.mocked(commands.workspaceCommand).mockResolvedValue(2);
    await open("d:/project/Other.ts", 17, 7);
    setActive(editor(3, "D:\\project\\Other.ts"));
    flush();
    expect(jumpTo).not.toHaveBeenCalled();
    setActive(editor(2, "D:\\project\\Other.ts"));
    flush();
    expect(jumpTo).not.toHaveBeenCalled();
    setActive(editor(1, "D:\\project\\source.ts"));
    flush();
    await open("d:/project/Other.ts", 17, 7);
    setActive(editor(2, "D:\\project\\Other.ts"));
    flush();
    expect(jumpTo).toHaveBeenCalledExactlyOnceWith(17, 7);

    await open("d:/project/other.ts", 3, 5);
    flush();
    expect(jumpTo).toHaveBeenCalledOnce();
  } finally {
    dispose();
  }
});
