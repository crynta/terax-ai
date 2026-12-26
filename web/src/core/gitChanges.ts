import type { WorkspaceEnv } from "@/core/commands";
import { IS_WINDOWS } from "@/core/platform";

export type RepositoryChangeReason = "mutation" | "head" | "refresh";

type RepositoryChange = (
  repoRoot: string,
  env: WorkspaceEnv | null,
  reason: RepositoryChangeReason,
) => void;

const listeners = new Set<RepositoryChange>();

export function notifyRepositoryChanged(
  repoRoot: string,
  env: WorkspaceEnv | null,
  reason: RepositoryChangeReason = "mutation",
) {
  for (const listener of listeners) listener(repoRoot, env, reason);
}

export function onRepositoryChanged(listener: RepositoryChange) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

// Repository invalidation also runs after index-only operations and failures.
// Only recheck paths a discard could have written, including a partial batch.
type FileRefreshListener = (
  env: WorkspaceEnv | null,
  paths: ReadonlySet<string>,
) => void;
const fileRefreshListeners = new Set<FileRefreshListener>();

export function worktreePathKey(path: string, env: WorkspaceEnv | null) {
  return IS_WINDOWS && env?.kind !== "wsl"
    ? path.replaceAll("\\", "/").toLowerCase()
    : path;
}

export function requestFileRefresh(
  repoRoot: string,
  env: WorkspaceEnv | null,
  paths: readonly string[],
) {
  if (!fileRefreshListeners.size) return;
  const root = worktreePathKey(repoRoot, env).replace(/\/$/, "");
  const files = new Set(
    paths.map((path) => `${root}/${worktreePathKey(path, env)}`),
  );
  for (const listener of fileRefreshListeners) listener(env, files);
}

export function onFileRefresh(listener: FileRefreshListener) {
  fileRefreshListeners.add(listener);
  return () => {
    fileRefreshListeners.delete(listener);
  };
}
