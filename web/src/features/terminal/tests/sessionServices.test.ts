import type { WorkspaceView_Serialize } from "@/core/commands";
import type { TerminalLinkHit } from "@shared/modules/terminal/ghostty/core/terminalLinks";
import type { createPtyBridge } from "@shared/modules/terminal/lib/ptyBridge";
import { createRoot, createSignal, flush } from "solid-js";
import { expect, it, vi } from "vitest";
import { useTerminalSessionServices } from "../sessionServices";

const mocks = vi.hoisted(() => ({
  createPtyBridge: vi.fn(),
  ptyOpen: vi.fn(),
  useTopic: vi.fn(),
  useTerminalAgents: vi.fn(),
  openTerminalLink: vi.fn(),
}));

vi.mock("@/core/commands", () => ({ commands: { ptyOpen: mocks.ptyOpen } }));
vi.mock("@/core/state", () => ({ useTopic: mocks.useTopic }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true }));
vi.mock("@shared/modules/terminal/lib/ptyBridge", () => ({
  createPtyBridge: mocks.createPtyBridge,
}));
vi.mock("../terminalSettings", () => ({
  createTerminalSettings: () => () => ({ terminalScrollback: 2000 }),
  createTerminalVisualSettings: () => ({
    font: () => null,
    themeRevision: () => null,
  }),
}));
vi.mock("../terminalAgents", () => ({
  useTerminalAgents: mocks.useTerminalAgents,
}));
vi.mock("../openTerminalLink", () => ({
  openTerminalLink: mocks.openTerminalLink,
}));

it("keeps the original workspace for pending PTY open and rejects stale link actions", async () => {
  const [workspace, setWorkspace] = createSignal<WorkspaceView_Serialize>({
    activeId: "one",
    spaceMru: ["one", "two"],
    spaces: [
      {
        id: "one",
        name: "One",
        root: "/home/user",
        env: { kind: "wsl", distro: "Ubuntu" },
        createdAt: null,
        updatedAt: null,
      },
      {
        id: "two",
        name: "Two",
        root: null,
        env: { kind: "local" },
        createdAt: null,
        updatedAt: null,
      },
    ],
  });
  mocks.useTopic.mockReturnValue({
    get value() {
      return workspace();
    },
  });
  const [entities, setEntities] =
    createSignal<Record<number, { activity: string }>>();
  mocks.useTerminalAgents.mockReturnValue(entities);

  const open = vi.fn(async () => {});
  const beginNavigation = vi.fn(() => ({ open, isCurrent: () => true }));
  const owner = createRoot((dispose) => ({
    dispose,
    ...useTerminalSessionServices(beginNavigation),
  }));
  try {
    const deps: Parameters<typeof createPtyBridge>[0] =
      mocks.createPtyBridge.mock.calls[0][0];
    expect(deps.getWorkspace()).toEqual({ kind: "wsl", distro: "Ubuntu" });
    setEntities({ 7: { activity: "idle" } });
    flush();
    expect(owner.services.isAgentActive(7)).toBe(true);
    expect(owner.services.isAgentActive(8)).toBe(false);

    const hit: TerminalLinkHit = {
      kind: "path",
      uri: "",
      text: "./readme.md",
      path: "./readme.md",
      segments: [],
    };
    owner.services.activateLink(hit, {
      cwd: "/home/user",
      isCurrent: () => true,
      focus: () => {},
    });
    await vi.waitFor(() =>
      expect(mocks.openTerminalLink).toHaveBeenCalledOnce(),
    );
    const [, context, spaceId, env, openEditor] =
      mocks.openTerminalLink.mock.calls[0];
    expect(beginNavigation).toHaveBeenCalledExactlyOnceWith("one");
    expect(openEditor).toBe(open);
    expect(spaceId).toBe("one");
    expect(env).toEqual({ kind: "wsl", distro: "Ubuntu" });
    expect(context.isCurrent()).toBe(true);

    setWorkspace((previous) => ({ ...previous, activeId: "two" }));
    flush();
    expect(context.isCurrent()).toBe(false);
    expect(deps.getWorkspace()).toEqual({ kind: "wsl", distro: "Ubuntu" });
    const rgb = [11, 22, 33] as const;
    const palette = Array.from({ length: 16 }, () => rgb);
    mocks.ptyOpen.mockResolvedValue(13);
    await expect(
      deps.ipc?.open({
        cols: 80,
        rows: 24,
        cwd: "/home/user",
        workspace: deps.getWorkspace(),
        blocks: false,
        shell: null,
        paneId: { leafId: 7, tabId: 3 },
        presentation: { class: "focused", nativeVt: true },
        colors: { foreground: rgb, background: rgb, cursor: rgb, palette },
      }),
    ).resolves.toBe(13);
    expect(mocks.ptyOpen).toHaveBeenCalledExactlyOnceWith(
      80,
      24,
      "/home/user",
      { kind: "wsl", distro: "Ubuntu" },
      false,
      null,
      { leafId: 7, tabId: 3 },
      { class: "focused", nativeVt: true },
      { foreground: rgb, background: rgb, cursor: rgb, palette },
    );
  } finally {
    owner.dispose();
  }
});
