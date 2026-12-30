import {
  commands,
  type TerminalColors,
  type WorkspaceEnv,
  type WorkspaceView_Serialize,
} from "@/core/commands";
import { useTopic } from "@/core/state";
import type { BeginEditorNavigation } from "@/features/panes";
import {
  createPtyBridge,
  type PtyColors,
} from "@/features/terminal/lib/ptyBridge";
import { toast } from "@/ui/toast";
import { isTauri } from "@tauri-apps/api/core";
import { untrack } from "solid-js";
import { terminalPage } from "./lib/ptyPage";
import { useTerminalAgents } from "./terminalAgents";
import {
  createTerminalSettings,
  createTerminalVisualSettings,
} from "./terminalSettings";

const LOCAL: WorkspaceEnv = { kind: "local" };

function wireColors(colors: PtyColors): TerminalColors {
  if (colors.palette.length !== 16)
    throw new RangeError("Expected the 16 ANSI terminal colors.");
  return {
    foreground: [...colors.foreground],
    background: [...colors.background],
    cursor: [...colors.cursor],
    palette: colors.palette.map((rgb) => [...rgb]) as TerminalColors["palette"],
  };
}

function showOutputPaused(
  status: "stalled" | "failed",
  retry: () => void,
  dismissPrevious: (() => void) | undefined,
) {
  dismissPrevious?.();
  const id = toast.error("Terminal output paused", {
    duration: Number.POSITIVE_INFINITY,
    description:
      status === "failed"
        ? "The terminal could not process output. Reopen this terminal to recover."
        : "Waiting for the terminal connection. Delivery will resume automatically.",
    action:
      status === "stalled" ? { label: "Retry", onClick: retry } : undefined,
  });
  return () => toast.dismiss(id);
}

export function useTerminalSessionServices(
  beginEditorNavigation?: BeginEditorNavigation,
) {
  const settings = createTerminalSettings();
  const { font, themeRevision } = createTerminalVisualSettings();
  const agents = useTerminalAgents();
  const workspace = isTauri()
    ? (useTopic("workspace") as { value?: WorkspaceView_Serialize })
    : undefined;
  const space = () => {
    const view = workspace?.value;
    return view?.spaces.find(({ id }) => id === view.activeId);
  };
  const owner = untrack(space);
  const ownerId = owner?.id;
  const env = owner ? { ...owner.env } : LOCAL;
  const openPty = createPtyBridge({
    ipc: {
      open: ({
        cols,
        rows,
        cwd,
        workspace,
        blocks,
        shell,
        paneId,
        presentation,
        colors,
      }) =>
        commands.ptyOpen(
          cols,
          rows,
          cwd,
          workspace,
          blocks,
          shell,
          paneId,
          presentation,
          colors ? wireColors(colors) : null,
        ),
      streamOpen: () => commands.ptyStreamOpen(terminalPage),
      resize: (id, cols, rows) =>
        commands.ptyResize(id, cols, rows, null, null),
      setColors: (id, colors) => commands.ptySetColors(id, wireColors(colors)),
      close: (id) => commands.ptyClose(id, terminalPage),
    },
    getWorkspace: () => env,
    // PTY lifecycle and agent detection publish directly to the Rust topic.
    ensureAgentActivity: async () => {},
    clearAgentActivity: () => {},
    showOutputPaused,
  });

  return {
    font,
    settings,
    themeRevision,
    services: {
      getPreferences: () => untrack(settings),
      showCopyFailure: () =>
        toast.error("Could not copy terminal selection", {
          id: "terminal-copy",
        }),
      openPty,
      isAgentActive: (ptyId: number) =>
        untrack(() => agents()?.[ptyId]?.activity != null),
      activateLink: (
        hit: import("@/features/terminal/ghostty/core/terminalLinks").TerminalLinkHit,
        context: {
          cwd: string | null;
          isCurrent: () => boolean;
          focus: () => void;
        },
      ) => {
        if (ownerId === undefined || !context.isCurrent()) return;
        const navigation =
          hit.kind === "path" || /^file:/i.test(hit.uri)
            ? beginEditorNavigation?.(ownerId)
            : undefined;
        const isCurrent = () =>
          context.isCurrent() &&
          (navigation?.isCurrent() ?? true) &&
          untrack(() => {
            const active = space();
            return active?.id === ownerId && sameEnvironment(active.env, env);
          });
        const focus = () => {
          if (isCurrent()) context.focus();
        };
        void import("./openTerminalLink")
          .then(({ openTerminalLink }) =>
            openTerminalLink(
              hit,
              { ...context, isCurrent, focus },
              ownerId,
              env,
              navigation?.open,
            ),
          )
          .catch(focus);
      },
    },
  };
}

function sameEnvironment(first: WorkspaceEnv, second: WorkspaceEnv) {
  return (
    first.kind === second.kind &&
    (first.kind === "local" ||
      (second.kind === "wsl" && first.distro === second.distro))
  );
}
