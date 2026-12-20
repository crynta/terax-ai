import { commands, type WorkspaceEnv } from "@/core/commands";
import { workspacePath } from "@/core/desktopPaths";
import { touchesPath } from "@/core/fileReload";
import { onFileRefresh, worktreePathKey } from "@/core/gitChanges";
import { parentDir } from "@/core/pathParent";
import { IS_WINDOWS } from "@/core/platform";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";

// Git can report an entire untracked directory as one path ending in "/".
// Probe the parents of this open file instead of scanning the discard list.
function includesFile(paths: ReadonlySet<string>, file: string) {
  if (paths.has(file)) return true;
  for (let i = file.lastIndexOf("/"); i > 0; i = file.lastIndexOf("/", i - 1)) {
    if (paths.has(file.slice(0, i + 1))) return true;
  }
  return false;
}

export function watchPreviewFile(
  path: string,
  workspace: WorkspaceEnv | null,
  ready: () => void,
  changed: () => void,
): () => void {
  const dirs = [parentDir(path, IS_WINDOWS && workspace?.kind !== "wsl")];
  const files = [path];
  const unlisten: Array<() => void> = [];
  let disposed = false;
  let initialized = false;
  let canonical: string | undefined;
  let registration: Promise<boolean> | undefined;

  const onTouched = (paths: string[]) => {
    // The initial snapshot covers events delivered during registration.
    if (disposed || !initialized) return;
    if (
      touchesPath(paths, path) ||
      (canonical && touchesPath(paths, canonical))
    )
      changed();
  };

  const win = getCurrentWebviewWindow();
  const track = async (pending: Promise<() => void>) => {
    const stop = await pending;
    if (disposed) stop();
    else unlisten.push(stop);
  };
  const canonicalize = commands
    .fsCanonicalize(path, workspace, null)
    .then((value) => {
      canonical = value;
    })
    .catch(() => {});

  // A native watch can emit during registration, so attach both listeners
  // before acquiring the watch or reading the first snapshot.
  void Promise.allSettled([
    track(
      win.listen<{ paths: string[] }>("fs:changed", ({ payload }) => {
        onTouched(
          payload.paths.map((value) => workspacePath(value, workspace)),
        );
      }),
    ),
    track(
      win.listen<{ path: string }>("fs:file-written", ({ payload }) => {
        onTouched([payload.path]);
      }),
    ),
    canonicalize,
  ]).then(async () => {
    if (disposed) return;
    registration = commands.fsWatchAdd(dirs, files, workspace).then(
      () => true,
      () => false,
    );
    await registration;
    if (disposed) return;
    initialized = true;
    const distro = workspace?.kind === "wsl" ? workspace.distro : undefined;
    const key = worktreePathKey(path, workspace);
    const resolved = canonical && worktreePathKey(canonical, workspace);
    unlisten.push(
      onFileRefresh((env, paths) => {
        if ((env?.kind === "wsl" ? env.distro : undefined) !== distro) return;
        if (
          includesFile(paths, key) ||
          (resolved && includesFile(paths, resolved))
        )
          changed();
      }),
    );
    ready();
  });

  return () => {
    if (disposed) return;
    disposed = true;
    for (const stop of unlisten) stop();
    void registration?.then((added) => {
      if (added)
        return commands.fsWatchRemove(dirs, files, workspace).catch(() => {});
    });
  };
}
