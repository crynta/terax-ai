import type { WorkspaceEnv } from "@/core/commands";
import { IS_MAC, IS_WINDOWS } from "@shared/lib/platform";

export const revealLabel = IS_MAC
  ? "Reveal in Finder"
  : IS_WINDOWS
    ? "Reveal in File Explorer"
    : "Reveal in File Manager";

export function hostRevealPath(path: string, workspace: WorkspaceEnv | null) {
  if (workspace?.kind !== "wsl") return path;
  const { distro } = workspace;
  if (
    !/^(?!\.)[A-Za-z0-9._ -]{1,255}$/.test(distro) ||
    distro.includes("..") ||
    !path.startsWith("/") ||
    path.startsWith("//") ||
    path.includes("\\") ||
    path.split("/").includes("..")
  )
    return undefined;
  return `//wsl.localhost/${distro}${path}`;
}
