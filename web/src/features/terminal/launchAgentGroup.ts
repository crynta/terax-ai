import { commands, type SpaceView_Serialize } from "@/core/commands";
import { paneLeafIds } from "@/features/panes";
import { toast } from "@/ui/toast";
import {
  type AgentLaunchRequest,
  findAgentLauncher,
  validateAgentLaunchCommand,
} from "@/features/agents";
import {
  ghosttyPtyIdForLeaf,
  whenGhosttySessionReady,
  writeToGhosttySession,
} from "@/features/terminal/ghostty/ghosttySession";
import { type Accessor, createEffect, createSignal, onCleanup } from "solid-js";

type Launch = {
  tabId: number;
  spaceId: string;
  command: string;
  hooksReady: Promise<unknown>;
};

export function createAgentGroupLauncher(
  space: Accessor<SpaceView_Serialize | undefined>,
  activeSpaceId: Accessor<string | undefined>,
) {
  const [pending, setPending] = createSignal<readonly Launch[]>([]);
  const frames = new Set<number>();
  let disposed = false;
  onCleanup(() => {
    disposed = true;
    for (const frame of frames) cancelAnimationFrame(frame);
  });

  createEffect(
    () => {
      const launches = pending();
      if (!launches.length) return [];
      const id = activeSpaceId();
      return launches.flatMap((launch) => {
        if (launch.spaceId !== id) return [];
        const tab = space()?.tabs.find((item) => item.id === launch.tabId);
        return tab?.kind === "terminal" && !tab.cold
          ? [{ launch, leaves: paneLeafIds(tab.tree) }]
          : [];
      });
    },
    (ready) => {
      for (const { launch, leaves } of ready) {
        setPending((items) => items.filter((item) => item !== launch));
        const frame = requestAnimationFrame(() => {
          frames.delete(frame);
          for (const leaf of leaves) {
            const expectedPty = whenGhosttySessionReady(leaf).then((ready) =>
              ready ? ghosttyPtyIdForLeaf(leaf) : null,
            );
            void Promise.all([expectedPty, launch.hooksReady])
              .then(([pty]) => {
                if (disposed) return;
                if (
                  pty !== null &&
                  ghosttyPtyIdForLeaf(leaf) === pty &&
                  writeToGhosttySession(leaf, `${launch.command}\r`)
                )
                  return;
                console.error(
                  `[terax] agent terminal ${leaf} closed before launch`,
                );
              })
              .catch((error: unknown) => {
                if (!disposed)
                  toast.error("Could not start the agent", {
                    description: String(error),
                  });
              });
          }
        });
        frames.add(frame);
      }
    },
  );

  return (tabId: number, spaceId: string, request: AgentLaunchRequest) => {
    const verified = validateAgentLaunchCommand(request.command);
    if (!verified.ok) return;
    const launcher = findAgentLauncher(request.agent);
    const hooksReady =
      launcher.supportsHooks && !["claude", "codex", "agy"].includes(launcher.id)
        ? commands.agentEnableHooks(launcher.id).catch((error: unknown) => {
            console.warn(
              `[terax] could not enable ${launcher.id} notifications:`,
              error,
            );
          })
        : Promise.resolve();
    setPending((items) => [
      ...items,
      { tabId, spaceId, command: verified.command, hooksReady },
    ]);
  };
}
