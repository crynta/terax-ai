import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  currentWorkspaceEnv,
  fsFor,
  type WorkspaceEnv,
} from "@/modules/workspace";

const FS_CHANGED_EVENT = "fs:changed";

type FsChangedPayload = { paths: string[]; env?: string };

/**
 * `paths` are directories. `files` (open editor buffers) are reported by their
 * own path when their size or mtime moves, because the native watcher only
 * reports which directory changed.
 */
export function watchAdd(
  paths: string[],
  files: string[] = [],
  workspace: WorkspaceEnv = currentWorkspaceEnv(),
): void {
  if (paths.length === 0 && files.length === 0) return;
  void fsFor(workspace)
    .watchAdd(paths, files)
    .catch(() => {});
}

export function watchRemove(
  paths: string[],
  files: string[] = [],
  workspace: WorkspaceEnv = currentWorkspaceEnv(),
): void {
  if (paths.length === 0 && files.length === 0) return;
  void fsFor(workspace)
    .watchRemove(paths, files)
    .catch(() => {});
}

export function listenFsChanged(
  handler: (paths: string[], env: string | undefined) => void,
): Promise<() => void> {
  return getCurrentWebviewWindow().listen<FsChangedPayload>(
    FS_CHANGED_EVENT,
    (e) => handler(e.payload.paths, e.payload.env),
  );
}

export function parentDir(path: string): string {
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  if (i <= 0) return path.slice(0, i + 1) || path;
  return path.slice(0, i);
}
