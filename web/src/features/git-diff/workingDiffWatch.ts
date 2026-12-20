import { commands, type WorkspaceEnv } from "@/core/commands";
import { onRepositoryChanged } from "@/core/gitChanges";
import { listen } from "@tauri-apps/api/event";

const watches = new Map<string, ReturnType<typeof connect>>();
const SETUP_GRACE_MS = 80;
type Reader = (kinds?: readonly string[]) => void;

function distro(env: WorkspaceEnv | null) {
  return env?.kind === "wsl" ? env.distro : null;
}

function release(key: string) {
  void commands.gitUnwatch(key).catch(() => {});
}

function connect(root: string, env: WorkspaceEnv | null) {
  const readers = new Set<Reader>();
  let started = false;
  let fallback = true;
  let key: string | undefined;
  let stop: (() => void) | undefined;

  function refresh(kinds?: readonly string[]) {
    clearTimeout(initial);
    started = true;
    for (const read of readers) read(kinds);
  }
  function onFocus() {
    if (fallback) refresh();
  }
  const initial = setTimeout(refresh, SETUP_GRACE_MS);
  const off = onRepositoryChanged((repo, source, reason) => {
    if (
      repo === root &&
      distro(env) === distro(source) &&
      (fallback || reason === "refresh")
    )
      refresh();
  });
  window.addEventListener("focus", onFocus);

  async function start() {
    if (env?.kind === "wsl") {
      const prefix = `${root.replace(/\/$/, "")}/`;
      const unlisten = await listen<{ path: string; workspace?: WorkspaceEnv }>(
        "fs:file-written",
        ({ payload }) => {
          if (
            payload.workspace?.kind === "wsl" &&
            payload.workspace.distro === env.distro &&
            payload.path.startsWith(prefix)
          )
            refresh(["worktree"]);
        },
      );
      if (!readers.size) return unlisten();
      stop = unlisten;
      return refresh();
    }
    const unlisten = await listen<{
      repo: string;
      kinds: string[];
      truncated?: boolean;
    }>("terax:git-changed", ({ payload }) => {
      if (key && key === payload.repo) {
        if (payload.truncated) fallback = true;
        refresh(payload.kinds);
      }
    });
    if (!readers.size) return unlisten();
    stop = unlisten;
    const info = await commands.gitWatch(root, env);
    if (!info.watching) return unavailable();
    if (!readers.size) return release(info.repo);
    key = info.repo;
    fallback = info.truncated;
    refresh();
  }

  function unavailable() {
    stop?.();
    stop = undefined;
    if (readers.size) refresh();
  }

  void start().catch(unavailable);
  return {
    add(read: Reader) {
      readers.add(read);
      if (started) read();
    },
    remove(read: Reader) {
      if (!readers.delete(read) || readers.size) return false;
      clearTimeout(initial);
      off();
      window.removeEventListener("focus", onFocus);
      stop?.();
      stop = undefined;
      if (key) release(key);
      return true;
    },
  };
}

export function watchWorkingDiff(
  root: string,
  env: WorkspaceEnv | null,
  read: Reader,
) {
  const id = JSON.stringify([distro(env), root]);
  const watch = watches.get(id) ?? connect(root, env);
  watches.set(id, watch);
  const listener: Reader = (kinds) => read(kinds);
  watch.add(listener);
  return () => {
    if (watch.remove(listener)) watches.delete(id);
  };
}
