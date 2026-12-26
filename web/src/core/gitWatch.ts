import { commands, type WorkspaceEnv } from "@/core/commands";
import { onRepositoryChanged } from "@/core/gitChanges";
import { listen } from "@tauri-apps/api/event";

const watches = new Map<string, ReturnType<typeof connect>>();
const SETUP_GRACE_MS = 80;
const MUTATION_GRACE_MS = 350;
const MUTATION_KINDS = ["index", "worktree"] as const;
const ALL_KINDS = ["head", "refs", ...MUTATION_KINDS] as const;
type Reader = (kinds?: readonly string[]) => void;

function distro(env: WorkspaceEnv | null) {
  return env?.kind === "wsl" ? env.distro : null;
}

function watchId(root: string, env: WorkspaceEnv | null) {
  return JSON.stringify([distro(env), root]);
}

function release(key: string) {
  void commands.gitUnwatch(key).catch(() => {});
}

function connect(root: string, env: WorkspaceEnv | null) {
  const readers = new Set<Reader>();
  let started = false;
  let mutation: ReturnType<typeof setTimeout> | undefined;
  let pendingKinds: readonly string[] = MUTATION_KINDS;
  let headChanges = 0;
  let fallback = true;
  let key: string | undefined;
  let stop: (() => void) | undefined;

  function refresh(kinds?: readonly string[]) {
    clearTimeout(initial);
    if (!started) kinds = undefined;
    if (
      mutation !== undefined &&
      (!kinds ||
        kinds.some((kind) => kind === "head" || pendingKinds.includes(kind)))
    ) {
      if (kinds && kinds !== pendingKinds)
        kinds = [...new Set([...kinds, ...pendingKinds])];
      clearTimeout(mutation);
      mutation = undefined;
      pendingKinds = MUTATION_KINDS;
    }
    started = true;
    for (const read of readers) read(kinds);
  }
  const refreshAll = () => refresh(ALL_KINDS);
  function onFocus() {
    if (fallback) refreshAll();
  }
  const initial = setTimeout(refresh, SETUP_GRACE_MS);
  const afterMutation = () => refresh(pendingKinds);
  const off = onRepositoryChanged((repo, source, reason) => {
    if (repo !== root || distro(env) !== distro(source)) return;
    if (reason === "refresh") refreshAll();
    else if (!key) refresh(reason === "head" ? ALL_KINDS : MUTATION_KINDS);
    else {
      if (reason === "head") pendingKinds = ALL_KINDS;
      mutation ??= setTimeout(afterMutation, MUTATION_GRACE_MS);
    }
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
    const earlyTruncation = new Set<string>();
    const unlisten = await listen<{
      repo: string;
      kinds: string[];
      truncated?: boolean;
    }>("terax:git-changed", ({ payload }) => {
      if (!key && payload.truncated) earlyTruncation.add(payload.repo);
      if (key && key === payload.repo) {
        if (payload.truncated) fallback = true;
        if (payload.kinds?.includes("head")) headChanges++;
        refresh(payload.kinds);
      }
    });
    if (!readers.size) return unlisten();
    stop = unlisten;
    const info = await commands.gitWatch(root, env);
    if (!info.watching) return unavailable();
    if (!readers.size) return release(info.repo);
    key = info.repo;
    fallback = info.truncated || earlyTruncation.has(key);
    earlyTruncation.clear();
    refresh();
  }

  function unavailable() {
    stop?.();
    stop = undefined;
    if (readers.size) refresh();
  }

  void start().catch(unavailable);
  return {
    observeHead() {
      const before = headChanges;
      return () => readers.size > 0 && !fallback && before !== headChanges;
    },
    add(read: Reader) {
      readers.add(read);
      if (started) read();
    },
    remove(read: Reader) {
      if (!readers.delete(read) || readers.size) return false;
      clearTimeout(initial);
      clearTimeout(mutation);
      off();
      window.removeEventListener("focus", onFocus);
      stop?.();
      stop = undefined;
      if (key) release(key);
      return true;
    },
  };
}

export function observeRepositoryHead(root: string, env: WorkspaceEnv | null) {
  return watches.get(watchId(root, env))?.observeHead();
}

export function watchRepository(
  root: string,
  env: WorkspaceEnv | null,
  read: Reader,
) {
  const id = watchId(root, env);
  const watch = watches.get(id) ?? connect(root, env);
  watches.set(id, watch);
  const listener: Reader = (kinds) => read(kinds);
  watch.add(listener);
  return () => {
    if (watch.remove(listener)) watches.delete(id);
  };
}
