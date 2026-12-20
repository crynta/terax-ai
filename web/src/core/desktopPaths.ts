import type { WorkspaceEnv } from "@/core/commands";
import { IS_MAC, IS_WINDOWS } from "@/core/platform";

/** Drive case and separators vary between the shell, file picker and LSP.
 * Preserve the case of every filename, including in case-sensitive directories. */
export function drivePathKey(path: string): string | null {
  return /^[a-z]:[\\/]/i.test(path)
    ? path[0].toUpperCase() + path.slice(1).replaceAll("\\", "/")
    : null;
}

/** A reused editor keeps its original path. The workspace still decides its tab ID. */
export function sameEditorPath(
  active: string | undefined,
  target: string,
): boolean {
  if (active === undefined) return false;
  if (active === target) return true;
  const key = drivePathKey(target);
  return key !== null && drivePathKey(active) === key;
}

export const revealLabel = IS_MAC
  ? "Reveal in Finder"
  : IS_WINDOWS
    ? "Reveal in File Explorer"
    : "Reveal in File Manager";

export function workspacePath(
  path: string,
  workspace: WorkspaceEnv | null | undefined,
): string {
  if (workspace?.kind !== "wsl") return path;
  const normalized = path.replaceAll("\\", "/");
  const share = /^\/\/(?:\?\/UNC\/)?(?:wsl\.localhost|wsl\$)\/([^/]+)/i.exec(
    normalized,
  );
  if (share && share[1].toLowerCase() === workspace.distro.toLowerCase()) {
    return normalized.slice(share[0].length) || "/";
  }
  const drive = /^(?:\/\/\?\/)?([a-z]):\//i.exec(normalized);
  if (!drive) return path;
  return `/mnt/${drive[1].toLowerCase()}/${normalized.slice(drive[0].length)}`;
}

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
