import type { SpaceView_Serialize } from "@/core/commands";
import { createRoot, createStore, flush } from "solid-js";
import { expect, it, vi } from "vitest";
import { createAgentGroupLauncher } from "../launchAgentGroup";

const mocks = vi.hoisted(() => ({
  agentEnableHooks: vi.fn(),
  ghosttyPtyIdForLeaf: vi.fn(),
  whenGhosttySessionReady: vi.fn(),
  writeToGhosttySession: vi.fn(),
}));
vi.mock("@/core/commands", () => ({ commands: mocks }));
vi.mock("@shared/modules/terminal/ghostty/ghosttySession", () => mocks);

const group: SpaceView_Serialize = {
  activeTabId: 44,
  tabMru: [44],
  tabs: [
    {
      kind: "terminal",
      id: 44,
      title: "Codex × 2",
      cold: false,
      tree: {
        kind: "split",
        id: 45,
        dir: "row",
        ratios: [0.5, 0.5],
        children: [
          { kind: "leaf", id: 46, slotId: null, cwd: null },
          { kind: "leaf", id: 47, slotId: null, cwd: null },
        ],
      },
      activeLeafId: 46,
      cwd: null,
      blocks: false,
      private: false,
      customTitle: "Codex × 2",
    },
  ],
};

it("runs the validated launch command after the owning tab publishes and its PTYs and hooks are ready", async () => {
  let hooksReady!: () => void;
  mocks.agentEnableHooks.mockReturnValue(
    new Promise<void>((resolve) => {
      hooksReady = resolve;
    }),
  );
  let ready!: (value: boolean) => void;
  mocks.whenGhosttySessionReady.mockImplementation((leaf: number) =>
    leaf === 46
      ? new Promise<boolean>((resolve) => {
          ready = resolve;
        })
      : Promise.resolve(true),
  );
  mocks.ghosttyPtyIdForLeaf.mockImplementation((leaf: number) => leaf + 1);
  mocks.writeToGhosttySession.mockReturnValue(true);
  const [space, setSpace] = createStore<SpaceView_Serialize>({
    ...group,
    tabs: [],
  });
  const { launch, dispose } = createRoot((dispose) => ({
    dispose,
    launch: createAgentGroupLauncher(
      () => space,
      () => "expected-space",
    ),
  }));
  try {
    launch(44, "expected-space", {
      agent: "codex",
      command: "codex\ninvalid",
      instances: 2,
    });
    expect(mocks.agentEnableHooks).not.toHaveBeenCalled();
    launch(44, "expected-space", {
      agent: "codex",
      command: " codex --profile dev ",
      instances: 2,
    });
    flush();
    expect(mocks.whenGhosttySessionReady).not.toHaveBeenCalled();
    setSpace((draft) => {
      draft.tabs.push(...group.tabs);
    });
    flush();
    await vi.waitFor(() =>
      expect(mocks.whenGhosttySessionReady).toHaveBeenCalledTimes(2),
    );
    expect(mocks.writeToGhosttySession).not.toHaveBeenCalled();
    hooksReady();
    await vi.waitFor(() =>
      expect(mocks.writeToGhosttySession).toHaveBeenCalledExactlyOnceWith(
        47,
        "codex --profile dev\r",
      ),
    );
    ready(true);
    await vi.waitFor(() =>
      expect(mocks.writeToGhosttySession).toHaveBeenLastCalledWith(
        46,
        "codex --profile dev\r",
      ),
    );
  } finally {
    dispose();
  }
});
