import { commands, type WorkspaceEnv } from "@/core/commands";
import { hostRevealPath } from "@/core/desktopPaths";
import { toast } from "@/ui/toast";
import { openItemLink } from "@/features/github/door";
import { openExternalUrl } from "@/core/external-link";
import type { TerminalLinkHit } from "@/features/terminal/ghostty/core/terminalLinks";
import { activateTerminalLink } from "@/features/terminal/lib/terminalLinkActivation";
import { homeDir } from "@tauri-apps/api/path";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { hostname } from "@tauri-apps/plugin-os";

export async function openTerminalLink(
  hit: TerminalLinkHit,
  context: { cwd: string | null; focus: () => void; isCurrent: () => boolean },
  spaceId: string,
  workspace: WorkspaceEnv,
  openEditor?: (path: string, line: number, column?: number) => Promise<void>,
) {
  // It opens inside Terax, so it needs no question even behind another text.
  if (
    hit.kind !== "path" &&
    context.isCurrent() &&
    (await openItemLink(hit.uri, context.cwd, workspace))
  )
    return;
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
      const host = hostRevealPath(path, workspace);
      if (!host) throw new Error("Cannot reveal path on host");
      await revealItemInDir(
        /^[A-Za-z]:/.test(host) ? host.replace(/\//g, "\\") : host,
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
