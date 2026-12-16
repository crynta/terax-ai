import type { WorkspaceEnv } from "@/core/commands";

type RepositoryChange = (repoRoot: string, env: WorkspaceEnv | null) => void;

const listeners = new Set<RepositoryChange>();

export function notifyRepositoryChanged(
  repoRoot: string,
  env: WorkspaceEnv | null,
) {
  for (const listener of listeners) listener(repoRoot, env);
}

export function onRepositoryChanged(listener: RepositoryChange) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
