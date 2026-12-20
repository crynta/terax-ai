import {
  commands,
  type GitHistoryCursor,
  type GitLogEntry,
  type GraphRow,
  type OpenTab_Deserialize,
  type RemoteWebInfo,
  type WorkspaceEnv,
} from "@/core/commands";
import { watchRepository } from "@/core/gitWatch";
import type { PaneCapabilities } from "@/features/panes";
import { Button } from "@/ui/button";
import { Spinner } from "@/ui/spinner";
import { VirtualList } from "@/ui/virtual-list/VirtualList";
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
    return !search() && (status() === "more" || !hasMore() || error())
      ? [...commits, null]
      : commits;
  });
  let viewport: HTMLDivElement | undefined;
  let cursor: GitHistoryCursor | null = null;
  let pageRead: { dirty: boolean } | undefined;
  let remoteRead: { dirty: boolean } | undefined;
  let filesGeneration = 0;
  const requestedFiles = new Map<string, CommitFilesState>();

  async function loadPage(
    more: boolean,
    keepMatchingHead = false,
    [repo, workspace] = scope(),
  ) {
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
      if (request === pageRead && !request.dirty)
        setError({ message: normalizeError(failure), more });
    } finally {
      if (request === pageRead) {
        pageRead = undefined;
        if (request.dirty) void loadPage(false, true, [repo, workspace]);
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
        void loadPage(false, true, repository);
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
