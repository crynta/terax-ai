import {
  commands,
  type GitHistoryCursor,
  type GitLogEntry,
  type GraphRow,
  type OpenTab_Deserialize,
  type RemoteWebInfo,
  type WorkspaceEnv,
} from "@/core/commands";
import type { PaneCapabilities } from "@/features/panes";
import { Button } from "@/ui/button";
import { Spinner } from "@/ui/spinner";
import { VirtualList } from "@/ui/virtual-list/VirtualList";
import { listen } from "@tauri-apps/api/event";
import {
  createEffect,
  createMemo,
  createSignal,
  Match,
  onSettled,
  Show,
  Switch,
} from "solid-js";
import { CommitDetail, type CommitFilesState } from "./CommitDetail";
import { CommitRow } from "./CommitRow";
import { normalizeError } from "./presentation";

const PAGE_SIZE = 30;
const ROW_HEIGHT = 32;
const NEAR_BOTTOM_PX = 240;
const FILES_CACHE_LIMIT = 16;
const GRID_TEMPLATE =
  "96px 60px minmax(0, 560px) minmax(12px, 1fr) minmax(140px, max-content) 96px 116px";

type Commit = { commit: GitLogEntry; graph: GraphRow | null };
type Selection = {
  commit: GitLogEntry;
  trigger: HTMLButtonElement;
  x: number;
  y: number;
};
type PageStatus = "initial" | "more" | "idle";
type PageError = { message: string; more: boolean };
type GitChange = {
  repo: string;
  kinds: ("head" | "refs" | "index" | "worktree")[];
};

export function GitHistoryPane(props: {
  repoRoot: string;
  workspace: WorkspaceEnv | null;
  active: boolean;
  onOpenFile: (
    tab: Extract<OpenTab_Deserialize, { kind: "gitCommitFile" }>,
  ) => void;
  registerCapabilities?: (
    capabilities: PaneCapabilities["git-history"],
  ) => () => void;
}) {
  const [rows, setRows] = createSignal<Commit[]>([]);
  const [railWidth, setRailWidth] = createSignal(22);
  const [status, setStatus] = createSignal<PageStatus>("initial");
  const [error, setError] = createSignal<PageError>();
  const [hasMore, setHasMore] = createSignal(false);
  const [query, setQuery] = createSignal("");
  const [remote, setRemote] = createSignal<RemoteWebInfo | null>(null);
  const [selection, setSelection] = createSignal<Selection>();
  const [fileStates, setFileStates] = createSignal(
    new Map<string, CommitFilesState>(),
  );
  const scope = createMemo(() => [props.repoRoot, props.workspace] as const);
  const search = createMemo(() => {
    const value = query().trim();
    return value.length >= 2 ? value : "";
  });
  const filtered = createMemo(() => {
    const needle = search().toLowerCase();
    if (!needle) return rows();
    return rows().filter(({ commit }) =>
      [commit.subject, commit.author, commit.authorEmail, commit.shortSha].some(
        (value) => value.toLowerCase().includes(needle),
      ),
    );
  });
  const items = createMemo(() => {
    const commits = filtered();
    return !search() && (status() === "more" || !hasMore() || error())
      ? [...commits, null]
      : commits;
  });
  let viewport: HTMLDivElement | undefined;
  let cursor: GitHistoryCursor | null = null;
  let generation = 0;
  let requestPending = false;
  let filesGeneration = 0;
  let remoteGeneration = 0;
  const requestedFiles = new Map<string, CommitFilesState>();

  async function loadPage(
    more: boolean,
    keepMatchingHead = false,
    [repo, workspace] = scope(),
  ) {
    const next = more ? cursor : null;
    if (more && (requestPending || !next)) return;
    const request = ++generation;
    requestPending = true;
    setStatus(more ? "more" : "initial");
    setError(undefined);
    try {
      const page = await commands.gitHistoryPage(
        repo,
        PAGE_SIZE,
        next,
        workspace,
      );
      if (request !== generation) return;
      if (
        keepMatchingHead &&
        rows()[0]?.commit.sha === page.commits[0]?.sha &&
        rows().length > 0
      )
        return;
      const graph = new Map(page.rows.map((row) => [row.sha, row]));
      const incoming = page.commits.map((commit) => ({
        commit,
        graph: graph.get(commit.sha) ?? null,
      }));
      cursor = page.nextCursor;
      setHasMore(cursor !== null);
      setRailWidth(page.railWidth);
      setRows((previous) => (more ? [...previous, ...incoming] : incoming));
      if (!more) setSelection(undefined);
    } catch (failure) {
      if (request === generation)
        setError({ message: normalizeError(failure), more });
    } finally {
      if (request === generation) {
        requestPending = false;
        setStatus("idle");
      }
    }
  }

  function loadNearBottom() {
    if (!props.active || search() || error() || !cursor || !viewport) return;
    const remaining =
      rows().length * ROW_HEIGHT - viewport.scrollTop - viewport.clientHeight;
    if (viewport.clientHeight > 0 && remaining < NEAR_BOTTOM_PX)
      void loadPage(true);
  }

  function refreshRemote([repo, workspace]: ReturnType<typeof scope>) {
    const request = ++remoteGeneration;
    void commands.gitHistoryRemoteWeb(repo, workspace).then(
      (info) => {
        if (request === remoteGeneration) setRemote(info);
      },
      () => {
        if (request === remoteGeneration) setRemote(null);
      },
    );
  }

  createEffect(scope, () => {
    setRows([]);
    setHasMore(false);
    setRemote(null);
    setSelection(undefined);
    cursor = null;
    requestedFiles.clear();
    setFileStates(new Map());
    filesGeneration++;
    return () => {
      generation++;
      filesGeneration++;
      remoteGeneration++;
      requestPending = false;
    };
  });

  createEffect(
    () => ({ scope: scope(), active: props.active }),
    ({ scope: repository, active }) => {
      const [repo, workspace] = repository;
      if (!active) {
        setSelection(undefined);
        return;
      }
      void loadPage(false, true, repository);
      refreshRemote(repository);
      let disposed = false;
      let unlisten: (() => void) | undefined;
      let watchKey: string | undefined;
      let watchFallback = true;
      const refresh = (keepMatchingHead = false) => {
        if (disposed) return;
        void loadPage(false, keepMatchingHead, repository);
        refreshRemote(repository);
      };
      const onFocus = () => {
        if (watchFallback) refresh(true);
      };
      window.addEventListener("focus", onFocus);
      window.addEventListener("resize", loadNearBottom);
      void listen<GitChange>("terax:git-changed", ({ payload }) => {
        if (
          payload.repo === watchKey &&
          payload.kinds.some((kind) => kind === "head" || kind === "refs")
        )
          refresh();
      })
        .then(async (stop) => {
          if (disposed) {
            stop();
            return;
          }
          unlisten = stop;
          const watch = await commands.gitWatch(repo, workspace);
          watchFallback = !watch.watching || watch.truncated;
          if (!watch.watching) return;
          if (disposed) {
            await commands.gitUnwatch(watch.repo);
            return;
          }
          watchKey = watch.repo;
        })
        .catch(() => {});
      return () => {
        disposed = true;
        generation++;
        remoteGeneration++;
        requestPending = false;
        window.removeEventListener("focus", onFocus);
        window.removeEventListener("resize", loadNearBottom);
        unlisten?.();
        if (watchKey) void commands.gitUnwatch(watchKey).catch(() => {});
      };
    },
  );

  createEffect(
    () => [rows().length, props.active, status(), search(), error()] as const,
    () => {
      const frame = requestAnimationFrame(loadNearBottom);
      return () => cancelAnimationFrame(frame);
    },
  );

  onSettled(() =>
    props.registerCapabilities?.({
      search: {
        kind: "git-history",
        setQuery: (value) => {
          setSelection(undefined);
          setQuery(value);
        },
        matches: () =>
          search()
            ? { query: query(), current: 0, total: filtered().length }
            : undefined,
        focus: () => viewport?.focus({ preventScroll: true }),
      },
    }),
  );

  async function fetchFiles(sha: string) {
    const cached = requestedFiles.get(sha);
    if (cached && cached.state !== "error") return;
    const version = filesGeneration;
    requestedFiles.delete(sha);
    requestedFiles.set(sha, { state: "loading" });
    setFileStates(new Map(requestedFiles));
    const [repo, workspace] = scope();
    let result: CommitFilesState;
    try {
      result = {
        state: "loaded",
        files: await commands.gitCommitFiles(repo, sha, workspace),
      };
    } catch (failure) {
      result = { state: "error", message: normalizeError(failure) };
    }
    if (version !== filesGeneration) return;
    requestedFiles.set(sha, result);
    for (const [key, entry] of requestedFiles) {
      if (requestedFiles.size <= FILES_CACHE_LIMIT) break;
      if (
        key !== sha &&
        key !== selection()?.commit.sha &&
        entry.state !== "loading"
      )
        requestedFiles.delete(key);
    }
    setFileStates(new Map(requestedFiles));
  }

  function select(
    commit: GitLogEntry,
    event: MouseEvent & { currentTarget: HTMLButtonElement },
  ) {
    if (selection()?.commit.sha === commit.sha) {
      setSelection(undefined);
      return;
    }
    const trigger = event.currentTarget;
    const rect = trigger.getBoundingClientRect();
    setSelection({
      commit,
      trigger,
      x: event.detail ? event.clientX : rect.left,
      y: event.detail ? event.clientY : rect.bottom,
    });
    void fetchFiles(commit.sha);
  }

  return (
    <div class="flex h-full min-h-0 flex-col bg-background [contain:layout_style]">
      <Show
        when={rows().length > 0}
        fallback={
          <div class="flex flex-1 flex-col items-center justify-center gap-2 px-6 text-center">
            <Switch
              fallback={
                <>
                  <div class="text-[13px] font-medium">No commits yet</div>
                  <div class="text-[11px] text-muted-foreground">
                    This branch has no commits.
                  </div>
                </>
              }
            >
              <Match when={status() === "initial"}>
                <Spinner class="size-4" />
                <span class="text-[11.5px] text-muted-foreground">
                  Loading commits…
                </span>
              </Match>
              <Match when={error()}>
                <div class="text-[13px] font-medium">
                  Could not load history
                </div>
                <div class="max-w-md text-[11px] leading-relaxed text-muted-foreground">
                  {error()?.message}
                </div>
                <Button size="sm" onClick={() => void loadPage(false)}>
                  Retry
                </Button>
              </Match>
            </Switch>
          </div>
        }
      >
        <div
          class="grid h-6 shrink-0 items-center gap-3 border-b border-border/40 bg-card/55 pr-3 text-[9.5px] font-semibold uppercase tracking-[0.14em] text-muted-foreground/70"
          style={{ "grid-template-columns": GRID_TEMPLATE }}
        >
          <div />
          <div class="pl-px">SHA</div>
          <div class="min-w-0">Subject</div>
          <div />
          <div class="ml-2">Author</div>
          <div class="text-right">Date</div>
          <div class="text-right">Changes</div>
        </div>
        <VirtualList
          aria-label="Git commits"
          tabindex={-1}
          class="min-h-0 flex-1 overflow-x-hidden [scrollbar-gutter:stable]"
          rowHeight={ROW_HEIGHT}
          items={items()}
          getKey={(item) => item?.commit.sha ?? "footer"}
          elementRef={(element) => {
            viewport = element;
          }}
          onScroll={() => {
            if (selection()) setSelection(undefined);
            loadNearBottom();
          }}
        >
          {(item) => (
            <Show
              when={item}
              fallback={
                <Switch
                  fallback={
                    <div class="py-2 text-center text-[10.5px] text-muted-foreground/65">
                      End of history
                    </div>
                  }
                >
                  <Match when={status() === "more"}>
                    <div class="flex h-full items-center justify-center gap-2 text-[11px] text-muted-foreground">
                      <Spinner class="size-3" />
                      Loading more…
                    </div>
                  </Match>
                  <Match when={error()}>
                    <div class="flex h-full items-center justify-center gap-2 text-[11px] text-destructive">
                      {error()?.message}
                      <Button
                        size="xs"
                        variant="ghost"
                        onClick={() => void loadPage(error()?.more ?? false)}
                      >
                        Retry
                      </Button>
                    </div>
                  </Match>
                </Switch>
              }
            >
              {(row) => (
                <CommitRow
                  commit={row().commit}
                  graphRow={row().graph}
                  railWidth={railWidth()}
                  query={search()}
                  active={selection()?.commit.sha === row().commit.sha}
                  gridTemplate={GRID_TEMPLATE}
                  onClick={(_sha, event) => select(row().commit, event)}
                />
              )}
            </Show>
          )}
        </VirtualList>
      </Show>
      <Show when={selection()} keyed={true}>
        {(selected: Selection) => (
          <CommitDetail
            commit={selected.commit}
            trigger={selected.trigger}
            x={selected.x}
            y={selected.y}
            files={fileStates().get(selected.commit.sha)}
            remote={remote()}
            onClose={() => setSelection(undefined)}
            onRetry={() => void fetchFiles(selected.commit.sha)}
            onOpenFile={(file) => {
              props.onOpenFile({
                kind: "gitCommitFile",
                repoRoot: props.repoRoot,
                sha: selected.commit.sha,
                shortSha: selected.commit.shortSha,
                subject: selected.commit.subject,
                path: file.path,
                originalPath: file.originalPath,
              });
              setSelection(undefined);
            }}
          />
        )}
      </Show>
    </div>
  );
}
