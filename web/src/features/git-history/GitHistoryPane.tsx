import {
  commands,
  type GitHistoryCursor,
  type GitHistoryPage_Serialize,
  type GitLogEntry,
  type GraphRow,
  type OpenTab_Deserialize,
  type RemoteWebInfo,
  type WorkspaceEnv,
} from "@/core/commands";
import { watchRepository } from "@/core/gitWatch";
import { cn } from "@/core/utils";
import type { PaneCapabilities } from "@/features/panes";
import { Button } from "@/ui/button";
import { EmptyState } from "@/ui/EmptyState";
import { Spinner } from "@/ui/spinner";
import { GitCommitIcon } from "@hugeicons/core-free-icons";
import {
  VirtualList,
  type VirtualListHandle,
} from "@/ui/virtual-list/VirtualList";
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
import {
  AUTHOR_COLUMN,
  COMMIT_COLUMNS,
  normalizeError,
  WIDE_ONLY,
} from "./presentation";

const PAGE_SIZE = 30;
const ROW_HEIGHT = 32;
const NEAR_BOTTOM_PX = 240;
const FILES_CACHE_LIMIT = 16;

type Commit = { commit: GitLogEntry; graph: GraphRow | null };
type Selection = {
  commit: GitLogEntry;
  trigger: HTMLButtonElement;
  x: number;
  y: number;
};
type PageStatus = "initial" | "more" | "idle";
type PageError = { message: string; more: boolean };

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
  onFocusSearch?: () => void;
}) {
  const [rows, setRows] = createSignal<Commit[]>([]);
  const [railWidth, setRailWidth] = createSignal(22);
  const [status, setStatus] = createSignal<PageStatus>("initial");
  const [error, setError] = createSignal<PageError>();
  const [hasMore, setHasMore] = createSignal(false);
  const [query, setQuery] = createSignal("");
  const [remote, setRemote] = createSignal<RemoteWebInfo | null>(null);
  const [selection, setSelection] = createSignal<Selection>();
  // One stop for Tab. The arrows move through the commits.
  const [spot, setSpot] = createSignal(0);
  const here = () => Math.min(spot(), filtered().length - 1);
  let list: VirtualListHandle | undefined;
  const [fileStates, setFileStates] = createSignal(
    new Map<string, CommitFilesState>(),
  );
  const scope = createMemo(() => [props.repoRoot, props.workspace] as const);
  const search = createMemo(() => (query().length >= 2 ? query() : ""));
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
    return search() || status() === "more" || !hasMore() || error()
      ? [...commits, null]
      : commits;
  });
  let viewport: HTMLDivElement | undefined;
  let firstPage: GitHistoryPage_Serialize | undefined;
  let cursor: GitHistoryCursor | null = null;
  let pageRead: { dirty: boolean } | undefined;
  let remoteRead: { dirty: boolean } | undefined;
  let filesGeneration = 0;
  const requestedFiles = new Map<string, CommitFilesState>();

  async function loadPage(more: boolean, [repo, workspace] = scope()) {
    if (pageRead) {
      if (!more) pageRead.dirty = true;
      return;
    }
    const next = more ? cursor : null;
    if (more && !next) return;
    const request = { dirty: false };
    pageRead = request;
    setStatus(more ? "more" : "initial");
    setError(undefined);
    try {
      const page = await commands.gitHistoryPage(
        repo,
        PAGE_SIZE,
        next,
        workspace,
      );
      if (request !== pageRead || request.dirty) return;
      if (!more) {
        // A fetch can deepen history without moving HEAD.
        if (firstPage && JSON.stringify(firstPage) === JSON.stringify(page))
          return;
        firstPage = page;
        const selected = selection();
        if (selected) {
          const commit = page.commits.find(
            (c) => c.sha === selected.commit.sha,
          );
          setSelection(commit && { ...selected, commit });
        }
      }
      const graph = new Map(page.rows.map((row) => [row.sha, row]));
      const incoming = page.commits.map((commit) => ({
        commit,
        graph: graph.get(commit.sha) ?? null,
      }));
      cursor = page.nextCursor;
      setHasMore(cursor !== null);
      setRailWidth(page.railWidth);
      setRows((previous) => (more ? [...previous, ...incoming] : incoming));
    } catch (failure) {
      if (request === pageRead && !request.dirty)
        setError({ message: normalizeError(failure), more });
    } finally {
      if (request === pageRead) {
        pageRead = undefined;
        if (request.dirty) void loadPage(false, [repo, workspace]);
        else setStatus("idle");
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

  async function refreshRemote(repository: ReturnType<typeof scope>) {
    if (remoteRead) {
      remoteRead.dirty = true;
      return;
    }
    const request = { dirty: false };
    remoteRead = request;
    const info = await commands
      .gitHistoryRemoteWeb(...repository)
      .catch(() => null);
    if (request !== remoteRead) return;
    remoteRead = undefined;
    if (request.dirty) void refreshRemote(repository);
    else setRemote(info);
  }

  createEffect(scope, () => {
    setRows([]);
    setHasMore(false);
    setRemote(null);
    setSelection(undefined);
    firstPage = undefined;
    cursor = null;
    requestedFiles.clear();
    setFileStates(new Map());
    filesGeneration++;
    return () => {
      filesGeneration++;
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
      void refreshRemote(repository);
      const release = watchRepository(repo, workspace, (kinds) => {
        if (kinds && !kinds.some((kind) => kind === "head" || kind === "refs"))
          return;
        void loadPage(false, repository);
        if (kinds) void refreshRemote(repository);
      });
      window.addEventListener("resize", loadNearBottom);
      return () => {
        pageRead = undefined;
        remoteRead = undefined;
        window.removeEventListener("resize", loadNearBottom);
        release();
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
          setQuery(value.trim());
        },
        clearQuery: () => {
          setSelection(undefined);
          setQuery("");
        },
        focus: () => props.onFocusSearch?.(),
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

  function onKeyDown(event: KeyboardEvent) {
    if (!viewport) return;
    const last = filtered().length - 1;
    const page = Math.max(
      1,
      Math.floor(viewport.clientHeight / ROW_HEIGHT) - 1,
    );
    const next = {
      ArrowDown: here() + 1,
      ArrowUp: here() - 1,
      PageDown: here() + page,
      PageUp: here() - page,
      Home: 0,
      End: last,
    }[event.key];
    if (
      next === undefined ||
      !(event.target as HTMLElement).matches("[aria-haspopup]")
    )
      return;
    event.preventDefault();
    const index = Math.max(0, Math.min(last, next));
    setSpot(index);
    list?.scrollToIndex(index);
    requestAnimationFrame(() =>
      viewport
        ?.querySelector<HTMLElement>('[aria-haspopup][tabindex="0"]')
        ?.focus({ preventScroll: true }),
    );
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
    <div
      class="@container flex h-full min-h-0 flex-col bg-background [contain:layout_style]"
      style={{ "--rail": `${Math.min(Math.max(railWidth() + 6, 50), 96)}px` }}
    >
      <Show
        when={rows().length > 0}
        fallback={
          <Switch
            fallback={
              <EmptyState icon={GitCommitIcon} title="No commits yet" />
            }
          >
            <Match when={status() === "initial"}>
              <div
                role="status"
                aria-label="Loading commits"
                class="flex flex-1 items-center justify-center text-muted-foreground"
              >
                <Spinner class="size-4" />
              </div>
            </Match>
            <Match when={error()}>
              <EmptyState
                icon={GitCommitIcon}
                title="Could not load the history"
                text={error()?.message}
              >
                <Button
                  size="xs"
                  variant="secondary"
                  onClick={() => void loadPage(false)}
                >
                  Try again
                </Button>
              </EmptyState>
            </Match>
          </Switch>
        }
      >
        <div
          class={cn(
            COMMIT_COLUMNS,
            "h-7 shrink-0 border-b border-border/40 pr-3 text-[11px] font-medium text-muted-foreground",
          )}
        >
          <div />
          <div class={cn(WIDE_ONLY, "pl-px")}>Commit</div>
          <div class="min-w-0">Subject</div>
          <div class={AUTHOR_COLUMN}>Author</div>
          <div class="text-right">Date</div>
          <div class={cn(WIDE_ONLY, "justify-end")}>Changes</div>
        </div>
        <VirtualList
          aria-label="Git commits"
          class="min-h-0 flex-1 overflow-x-hidden [scrollbar-gutter:stable]"
          rowHeight={ROW_HEIGHT}
          items={items()}
          getKey={(item) => item?.commit.sha ?? "footer"}
          keepMountedKey={filtered()[here()]?.commit.sha}
          onKeyDown={onKeyDown}
          listRef={(handle) => {
            list = handle;
          }}
          elementRef={(element) => {
            viewport = element;
          }}
          onScroll={() => {
            if (selection()) setSelection(undefined);
            loadNearBottom();
          }}
        >
          {(item, index) => (
            <Show
              when={item}
              fallback={
                <Switch
                  fallback={
                    <div class="py-2 text-center text-[11px] text-muted-foreground">
                      {search() && !filtered().length
                        ? "No commits match"
                        : "End of history"}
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
                  <Match when={hasMore()}>
                    <div class="flex h-full items-center justify-center gap-2 text-[11px] text-muted-foreground">
                      {filtered().length ? "Searched" : "No match in"} the last{" "}
                      {rows().length} commits
                      <Button
                        size="xs"
                        variant="ghost"
                        onClick={() => void loadPage(true)}
                      >
                        Search older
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
                  tabindex={here() === index ? 0 : -1}
                  onClick={(_sha, event) => {
                    setSpot(index);
                    select(row().commit, event);
                  }}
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
            point={{ x: selected.x, y: selected.y }}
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
