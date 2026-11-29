import { openExternalUrl } from "@/lib/external-link";
import { getLspNavigator } from "@/modules/lsp/lib/navigator";
import type { TerminalLinkHit } from "@/modules/terminal/ghostty/core/terminalLinks";
import { getWslHome, type WorkspaceEnv } from "@/modules/workspace";
import { invoke } from "@tauri-apps/api/core";
import { homeDir } from "@tauri-apps/api/path";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { hostname } from "@tauri-apps/plugin-os";
import { toast } from "sonner";
import {
  type LinkActivationContext as CoreLinkContext,
  type LinkActivationDeps,
  activateTerminalLink as runLinkActivation,
  type StatKind,
} from "./terminalLinkActivation";

export type { LinkActivationDeps } from "./terminalLinkActivation";

export type LinkActivationContext = CoreLinkContext & {
  readonly workspace: WorkspaceEnv;
};

export function activateTerminalLink(
  hit: TerminalLinkHit,
  context: LinkActivationContext,
  deps: LinkActivationDeps = defaultDeps(context),
): Promise<void> {
  return runLinkActivation(hit, context, deps);
}

function defaultDeps(context: LinkActivationContext): LinkActivationDeps {
  const workspace = context.workspace;
  const navigator = getLspNavigator();
  return {
    openUrl: (url, focus) => openExternalUrl(url, focus),
    stat: async (path, localOnly) => {
      const stat = await invoke<{ kind: StatKind }>("fs_stat", {
        path,
        localOnly,
        workspace,
      }).catch(() => null);
      return stat?.kind ?? null;
    },
    canonicalize: (path, localOnly) =>
      invoke<string>("fs_canonicalize", {
        path,
        localOnly,
        workspace,
      }).catch(() => null),
    home: async () => {
      try {
        return workspace.kind === "wsl"
          ? await getWslHome(workspace.distro)
          : await homeDir();
      } catch {
        return null;
      }
    },
    hostname: () => hostname().catch(() => null),
    openInEditor: (path, line) => navigator?.openFile(path, line),
    reveal: async (path) => {
      if (workspace.kind !== "local") return;
      await revealItemInDir(
        /^[A-Za-z]:/.test(path) ? path.replace(/\//g, "\\") : path,
      );
    },
    inform: (title, description) => toast(title, { description }),
    confirm: ({ title, description, onConfirm }) =>
      toast(title, {
        description,
        duration: 15_000,
        action: { label: "Open", onClick: onConfirm },
      }),
  };
}
