import { commands, type Tab_Serialize } from "@/core/commands";
import { createEditorOpener } from "@/features/panes/openEditor";
import { createRoot, createSignal, flush } from "solid-js";
import { expect, it, vi } from "vitest";

vi.mock("@/core/commands", () => ({
  commands: {
    workspaceCommand: vi.fn(),
    paletteRecordRecentFile: vi.fn(async () => null),
  },
}));
const editor = (
  id: number,
  path: string,
): Extract<Tab_Serialize, { kind: "editor" }> => ({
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
          tabs: () => [tab()],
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

it("reuses the exact Windows tab path and delivers the location after activation", async () => {
  const source = editor(1, "D:\\project\\source.ts");
  const target = editor(2, "D:\\project\\Other.ts");
  const exact = editor(3, "D:/project/Other.ts");
  const [active, setActive] = createSignal(source);
  const jumpTo = vi.fn();
  const [open, dispose] = createRoot(
    (dispose) =>
      [
        createEditorOpener({
          tabs: () => [source, target, exact],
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
    expect(commands.workspaceCommand).toHaveBeenLastCalledWith({
      kind: "openTab",
      activate: true,
      spaceId: "a",
      tab: { kind: "editor", path: "D:\\project\\Other.ts", pin: true },
    });
    setActive(target);
    flush();
    expect(jumpTo).toHaveBeenCalledExactlyOnceWith(17, 7);
    await open("d:/project/other.ts", 3, 5);
    expect(commands.workspaceCommand).toHaveBeenLastCalledWith(
      expect.objectContaining({
        tab: expect.objectContaining({ path: "d:/project/other.ts" }),
      }),
    );
    expect(jumpTo).toHaveBeenCalledOnce();
    vi.mocked(commands.workspaceCommand).mockResolvedValue(3);
    await open(exact.path, 9, 2);
    expect(commands.workspaceCommand).toHaveBeenLastCalledWith(
      expect.objectContaining({
        tab: expect.objectContaining({ path: exact.path }),
      }),
    );
    setActive(exact);
    flush();
    expect(jumpTo).toHaveBeenLastCalledWith(9, 2);
  } finally {
    dispose();
  }
});
