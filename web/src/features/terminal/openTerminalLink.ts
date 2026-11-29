import { commands, type WorkspaceEnv } from "@/core/commands";
import { toast } from "@/ui/toast";
import { openExternalUrl } from "@shared/lib/external-link";
import type { TerminalLinkHit } from "@shared/modules/terminal/ghostty/core/terminalLinks";
import { activateTerminalLink } from "@shared/modules/terminal/lib/terminalLinkActivation";
import { homeDir } from "@tauri-apps/api/path";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { hostname } from "@tauri-apps/plugin-os";

export function openTerminalLink(
  hit: TerminalLinkHit,
  context: { cwd: string | null; focus: () => void; isCurrent: () => boolean },
  spaceId: string,
  workspace: WorkspaceEnv,
  openEditor?: (path: string, line: number, column?: number) => Promise<void>,
) {
  return activateTerminalLink(hit, context, {
    openUrl: openExternalUrl,
    stat: (path, localOnly) =>
      commands.fsStat(path, workspace, localOnly).then(
        ({ kind }) => kind,
        () => null,
      ),
    canonicalize: (path, localOnly) =>
      commands.fsCanonicalize(path, workspace, localOnly).catch(() => null),
    home: () =>
      (workspace.kind === "wsl"
        ? commands.wslHome(workspace.distro)
        : homeDir()
      ).catch(() => null),
    hostname: () => hostname().catch(() => null),
    openInEditor: (path, line, column) => {
      const opening = openEditor
        ? openEditor(path, line, column)
        : commands.workspaceCommand({
            kind: "openTab",
            spaceId,
            tab: { kind: "editor", path, pin: true },
            activate: true,
          });
      void opening.catch((error: unknown) =>
        toast.error("Could not open file", { description: String(error) }),
      );
    },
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
  });
}
