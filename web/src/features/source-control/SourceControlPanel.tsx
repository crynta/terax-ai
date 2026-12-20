import {
  commands,
  type GitBranchEntry_Serialize,
  type GitChangedFile_Serialize,
  type OpenTab_Deserialize,
  type ScmSummary_Serialize,
  type ScmTopics,
  type WorkspaceEnv,
} from "@/core/commands";
import {
  notifyRepositoryChanged,
  type RepositoryChangeReason,
  requestFileRefresh,
} from "@/core/gitChanges";
import { observeRepositoryHead } from "@/core/gitWatch";
import { IS_MAC, IS_WINDOWS } from "@/core/platform";
import { useStateStreamToken, useTopic } from "@/core/state";
import { ScmTooltip } from "@/features/source-control/ScmTooltip";
import { Button } from "@/ui/button";
import { Checkbox } from "@/ui/checkbox";
import { AlertDialog } from "@/ui/dialog";
import { Icon } from "@/ui/Icon";
import { MenuItem, MenuLabel, MenuSeparator } from "@/ui/menu-items";
import { DropdownMenu } from "@/ui/menu-popup";
import { Spinner } from "@/ui/spinner";
import { Textarea } from "@/ui/textarea";
import {
  AiContentGenerator02Icon,
  ArrowDown01Icon,
  ArrowRight01Icon,
  ArrowUp01Icon,
  CheckmarkCircle01Icon,
  Download01Icon,
  Folder01Icon,
  FolderCloudIcon,
  FolderGitTwoIcon,
  GitBranchIcon,
  Refresh01Icon,
} from "@hugeicons/core-free-icons";
import {
  createMemo,
  createSignal,
  createUniqueId,
  For,
  Match,
  onCleanup,
  Show,
  Switch,
  untrack,
} from "solid-js";
import { ChangedFiles, fileName } from "./ChangedFiles";
import { HunkDialog, type HunkTarget } from "./HunkDialog";

type Props = {
  visible?: boolean;
  topics: ScmTopics | null | undefined;
  workspace: WorkspaceEnv | null;
  openError?: string;
  fixed?: boolean;
  onRetry?(): void;
  onPinRepository?(repoRoot: string): void;
  onFollowRepositoryContext?(): void;
  onNavigateToPath?(path: string): void;
  onOpenFile?(path: string): void;
  onOpenDiff(
    tab: Extract<OpenTab_Deserialize, { kind: "gitDiff" }>,
  ): void | Promise<void>;
  onOpenHistory?(): void | Promise<void>;
  generateCommitMessage?(
    repo: string,
    workspace: WorkspaceEnv | null,
  ): Promise<string>;
};

function PanelCenter(props: {
  title: string;
  body?: string;
  onRetry?: () => void;
}) {
  return (
    <div class="flex flex-1 flex-col items-center justify-center gap-2 p-4 text-center text-xs text-muted-foreground">
      <span class="font-medium text-foreground">{props.title}</span>
      <Show when={props.body}>
        <p>{props.body}</p>
      </Show>
      <Show when={props.onRetry}>
        {(retry) => (
          <Button size="sm" onClick={() => retry()()}>
            Retry
          </Button>
        )}
      </Show>
    </div>
  );
}

type Draft = {
  repoId: string;
  message: string;
  amend: boolean;
  selected?: string;
  edit: symbol;
};

const emptyDraft = (repoId: string): Draft => ({
  repoId,
  message: "",
  amend: false,
  edit: Symbol(),
});

export function SourceControlPanel(props: Props) {
  const [draft, setDraft] = createSignal<Draft>();
  const [actions, setActions] = createSignal<ReadonlyMap<string, RepoAction>>(
    new Map(),
  );
  const running = new Set<string>();
  const timers = new Map<string, ReturnType<typeof setTimeout>>();
  let mounted = true;
  onCleanup(() => {
    mounted = false;
    for (const timer of timers.values()) clearTimeout(timer);
  });

  function updateAction(repoId: string, action?: RepoAction) {
    if (!mounted) return;
    clearTimeout(timers.get(repoId));
    timers.delete(repoId);
    setActions((current) => {
      const next = new Map(current);
      if (action) next.set(repoId, action);
      else next.delete(repoId);
      return next;
    });
    if (action?.feedback)
      timers.set(
        repoId,
        setTimeout(() => updateAction(repoId), 3900),
      );
  }

  async function run(
    repoId: string,
    label: string,
    perform: () => Promise<string> | Promise<void>,
    onComplete?: () => void,
  ) {
    if (running.has(repoId)) return;
    running.add(repoId);
    updateAction(repoId, { busy: label });
    let feedback: Feedback | undefined;
    try {
      const result = await perform();
      if (result) feedback = { kind: "success", text: result };
    } catch (error) {
      feedback = { kind: "error", text: String(error) };
    } finally {
      running.delete(repoId);
      updateAction(repoId, feedback && { feedback });
      onComplete?.();
    }
  }
  return (
    <Show when={props.visible !== false}>
      <aside
        class="flex h-full min-w-0 flex-col [contain:layout_style]"
        aria-label="Source control"
      >
        <Show
          when={props.topics}
          keyed
          fallback={
            <PanelCenter
              title={
                props.openError
                  ? "Source control error"
                  : props.topics === undefined
                    ? "Loading repository"
                    : "No repository"
              }
              body={
                props.openError ??
                (props.topics === null
                  ? "The active workspace is not inside a Git repository."
                  : undefined)
              }
              onRetry={props.openError ? props.onRetry : undefined}
            />
          }
        >
          {(topics) => (
            <RepositoryPanel
              panel={props}
              topics={topics}
              draft={draft()}
              action={actions().get(topics.repoId)}
              run={(label, perform, onComplete) =>
                run(topics.repoId, label, perform, onComplete)
              }
              reportFeedback={(feedback) => {
                if (!running.has(topics.repoId))
                  updateAction(topics.repoId, { feedback });
              }}
              updateDraft={(update) => setDraft(update)}
            />
          )}
        </Show>
      </aside>
    </Show>
  );
}

type Feedback = { kind: "success" | "error"; text: string };
type RepoAction = { busy?: string; feedback?: Feedback };

function RepositoryPanel(props: {
  panel: Props;
  topics: ScmTopics;
  draft?: Draft;
  action?: RepoAction;
  run(
    label: string,
    perform: () => Promise<string> | Promise<void>,
    onComplete?: () => void,
  ): Promise<void>;
  reportFeedback(feedback: Feedback): void;
  updateDraft(update: (current: Draft | undefined) => Draft | undefined): void;
}) {
  const panel = () => props.panel;
  const topics = untrack(() => props.topics);
  const summaryStore = useTopic(topics.summaryTopic) as {
    value?: ScmSummary_Serialize;
  };
  const filesStore = useTopic(topics.filesTopic) as {
    value?: Record<string, GitChangedFile_Serialize>;
  };
  const token = useStateStreamToken();
  const summary = () => summaryStore.value;
  const repo = () => topics.repoRoot;
  const workspace = () => panel().workspace;
  const files = createMemo(() => Object.values(filesStore.value ?? {}));
  const draft = () =>
    props.draft?.repoId === topics.repoId ? props.draft : undefined;
  const message = () => draft()?.message ?? "";
  const amend = () => draft()?.amend ?? false;
  const selected = () => draft()?.selected;
  const editDraft = (
    edit: Partial<Pick<Draft, "message" | "amend" | "selected">>,
  ) =>
    props.updateDraft((current) => {
      const previous =
        current?.repoId === topics.repoId ? current : emptyDraft(topics.repoId);
      return {
        ...previous,
        ...edit,
        edit:
          edit.message !== undefined || edit.amend !== undefined
            ? Symbol()
            : previous.edit,
      };
    });
  const busy = () => props.action?.busy;
  const feedback = () => props.action?.feedback;
  const repoLabel = () =>
    fileName(repo(), IS_WINDOWS && workspace()?.kind !== "wsl");
  const [discard, setDiscard] =
    createSignal<readonly GitChangedFile_Serialize[]>();
  const [hunkTarget, setHunkTarget] = createSignal<HunkTarget>();
  const [branches, setBranches] = createSignal<GitBranchEntry_Serialize[]>();
  const [branchError, setBranchError] = createSignal<string>();
  const amendId = createUniqueId();
  let active = true;
  let branchRequest = 0;
  onCleanup(() => {
    active = false;
  });

  function runMutation(
    label: string,
    perform: (
      root: string,
      env: WorkspaceEnv | null,
    ) => Promise<string> | Promise<void>,
    reason: RepositoryChangeReason = "mutation",
  ) {
    const root = repo();
    const env = workspace();
    const observed =
      reason === "head" ? observeRepositoryHead(root, env) : undefined;
    return props.run(
      label,
      () => perform(root, env),
      () =>
        notifyRepositoryChanged(root, env, observed?.() ? "mutation" : reason),
    );
  }

  function stage(paths: string[], unstage: boolean) {
    if (!paths.length) return;
    void runMutation(unstage ? "Unstaging…" : "Staging…", async (root, env) => {
      const operation = unstage ? commands.gitUnstage : commands.gitStage;
      await operation(root, paths, env);
    });
  }

  function confirmDiscard(files: readonly GitChangedFile_Serialize[]) {
    setDiscard(undefined);
    void runMutation("Discarding…", async (root, env) => {
      const entries = files.map(({ path, untracked }) => ({ path, untracked }));
      let completed = false;
      try {
        await commands.gitDiscard(root, entries, env);
        completed = true;
      } finally {
        // Restore may succeed before clean fails. One collapsed directory
        // can also contain both removed and locked files.
        if (completed || entries.length > 1 || entries[0]?.path.endsWith("/"))
          requestFileRefresh(
            root,
            env,
            entries.map(({ path }) => path),
          );
      }
    });
  }

  const canCommit = () =>
    !busy() && (amend() || (!!summary()?.stagedCount && !!message().trim()));
  const canGenerate = () =>
    !busy() && !!summary()?.stagedCount && !!panel().generateCommitMessage;
  const commitHint = () => {
    if (busy()) return "Wait for the current Git action to finish.";
    if (!amend() && !summary()?.stagedCount)
      return "Stage changes to enable commit.";
    if (!amend() && !message().trim())
      return "Enter a commit message to enable commit.";
    return `Commit with ${IS_MAC ? "⌘↩" : "Ctrl+Enter"}.`;
  };
  const generateHint = () => {
    const reason = !panel().generateCommitMessage
      ? "Connect an AI provider to generate a commit message"
      : busy() === "Generating commit message…"
        ? busy()
        : busy()
          ? "Wait for the current Git action to finish"
          : !summary()?.stagedCount
            ? "Stage changes to generate a commit message"
            : "Generate commit message";
    return `${reason} (${IS_MAC ? "⌘G" : "Ctrl+G"})`;
  };
  function generateCommitMessage() {
    const generate = panel().generateCommitMessage;
    if (!generate || !canGenerate()) return;
    const env = workspace();
    const original = draft()?.edit;
    void props.run("Generating commit message…", async () => {
      const message = await generate(repo(), env);
      if (!active || workspace() !== env) return;
      props.updateDraft((current) => {
        if (current?.edit !== original) return current;
        return {
          ...(current ?? emptyDraft(topics.repoId)),
          message,
          edit: Symbol(),
        };
      });
    });
  }

  function commit() {
    if (!canCommit()) return;
    const isAmend = amend();
    const text = message().trim();
    const submitted = draft();
    void runMutation(
      isAmend ? "Amending…" : "Committing…",
      async (root, env) => {
        const result = await commands.gitCommit(
          root,
          isAmend ? { amend: text } : text,
          env,
        );
        props.updateDraft((current) =>
          current?.repoId === topics.repoId && current.edit === submitted?.edit
            ? { ...current, message: "", amend: false, edit: Symbol() }
            : current,
        );
        return `${isAmend ? "Amended" : "Committed"} ${result.commitSha.slice(0, 7)} ${result.summary}`;
      },
      "head",
    );
  }

  const hasUpstream = () => !!summary()?.upstream;
  const diverged = () => !!summary()?.ahead && !!summary()?.behind;
  const pullHint = () => {
    if (busy() === "Pulling…") return "Pulling…";
    if (diverged()) return "Branch diverged — resolve in terminal";
    if (!hasUpstream()) return "No upstream configured";
    const behind = summary()?.behind ?? 0;
    if (!behind) return "Already up to date";
    return `Pull ${behind} ${behind === 1 ? "commit" : "commits"} (fast-forward)`;
  };
  const pushHint = () => {
    const status = summary();
    if (busy()) return "Wait for the current Git action to finish.";
    if (status?.isDetached) return "Switch to a branch to push.";
    if (!status?.upstream)
      return "Configure or publish this branch in the terminal to enable push.";
    if (status.behind > 0)
      return "Pull remote changes before pushing local commits.";
    if (status.ahead === 0)
      return `No local commits to push to ${status.upstream}.`;
    return `Pushes to ${status.upstream}.`;
  };
  function fetchRemote() {
    void props.run("Fetching…", async () => {
      await commands.gitFetch(repo(), workspace());
      return "Fetch completed";
    });
  }
  function pull() {
    void runMutation(
      "Pulling…",
      async (root, env) => {
        await commands.gitPullFfOnly(root, env);
        return "Pull completed";
      },
      "head",
    );
  }
  function push() {
    const upstream = summary()?.upstream;
    void props.run("Pushing…", async () => {
      const result = await commands.gitPush(repo(), null, workspace());
      return result.pushed
        ? upstream
          ? `Pushed to ${upstream}`
          : "Push completed"
        : "Nothing to push";
    });
  }
  function refresh() {
    const session = token();
    if (!session) return;
    void runMutation(
      "Refreshing…",
      async () => {
        await commands.scmRefresh(topics.repoId, "auto", session);
      },
      "refresh",
    );
  }

  function reportOpenError(error: unknown) {
    if (active) props.reportFeedback({ kind: "error", text: String(error) });
  }

  function openDiff(file: GitChangedFile_Serialize, staged: boolean) {
    editDraft({ selected: file.path });
    void Promise.resolve(
      panel().onOpenDiff({
        kind: "gitDiff",
        path: file.path,
        repoRoot: repo(),
        mode: staged ? "+" : "-",
        originalPath: file.originalPath,
        pin: false,
      }),
    ).catch(reportOpenError);
  }

  function openBranches() {
    const id = ++branchRequest;
    setBranches(undefined);
    setBranchError(undefined);
    void commands.gitListBranches(repo(), workspace()).then(
      (result) => {
        if (active && id === branchRequest) setBranches(result.branches);
      },
      (error) => {
        if (active && id === branchRequest) setBranchError(String(error));
      },
    );
  }

  const localBranches = createMemo(
    () => branches()?.filter((entry) => entry.kind === "local") ?? [],
  );
  const worktrees = createMemo(
    () => branches()?.filter((entry) => entry.kind === "worktree") ?? [],
  );
  const branchLabel =
    "text-[10.5px] font-semibold uppercase tracking-[0.12em] text-muted-foreground/85";
  const branchItem = "cursor-pointer gap-2 text-[12px]";

  const status = createMemo<Feedback | undefined>(() => {
    const local = feedback();
    if (local?.kind === "error") return local;
    const remoteError = summary()?.lastRemoteError;
    return remoteError ? { kind: "error", text: remoteError } : local;
  });

  return (
    <>
      <header class="flex shrink-0 items-center justify-between gap-2 border-b border-border/50 px-3 pb-2.5 pt-3">
        <div class="flex min-w-0 items-center gap-1.5">
          <DropdownMenu
            class="w-56"
            align="start"
            onOpen={openBranches}
            trigger={({ id, triggerId, open, toggle, onKeyDown }) => (
              <button
                id={triggerId}
                type="button"
                aria-haspopup="menu"
                aria-expanded={open() ? "true" : "false"}
                aria-controls={open() ? id : undefined}
                aria-label="Switch branch"
                title={repo()}
                disabled={!!busy()}
                class="inline-flex min-w-0 cursor-pointer items-center gap-1.5 rounded-md bg-foreground/5 px-2 py-1 text-[11.5px] font-medium leading-none hover:bg-foreground/10"
                onClick={toggle}
                onKeyDown={onKeyDown}
              >
                <Icon
                  icon={FolderGitTwoIcon}
                  size={12}
                  class="shrink-0 text-muted-foreground"
                />
                <span class="max-w-22 truncate">{repoLabel()}</span>
                <span class="text-muted-foreground/60">/</span>
                <span class="max-w-24 truncate">
                  {summary()?.branch || "Loading"}
                </span>
              </button>
            )}
          >
            {() => (
              <>
                <MenuLabel class={branchLabel}>Repository</MenuLabel>
                <div
                  class="truncate px-2 pb-1.5 text-[11px] text-muted-foreground"
                  title={repo()}
                >
                  {repo()}
                </div>
                <Show when={panel().fixed && panel().onFollowRepositoryContext}>
                  <MenuItem
                    class={branchItem}
                    onSelect={() => panel().onFollowRepositoryContext?.()}
                  >
                    Follow Active Context
                  </MenuItem>
                </Show>
                <Show when={!panel().fixed && panel().onPinRepository}>
                  <MenuItem
                    class={branchItem}
                    onSelect={() => panel().onPinRepository?.(repo())}
                  >
                    Pin Repository
                  </MenuItem>
                </Show>
                <MenuSeparator />
                <Switch>
                  <Match when={branchError()}>
                    <div class="px-3 py-3 text-[11px] leading-snug text-destructive">
                      {branchError()}
                    </div>
                  </Match>
                  <Match when={!branches()}>
                    <div class="flex items-center gap-2 px-3 py-3 text-[11px] text-muted-foreground">
                      <Spinner class="size-3" />
                      Loading branches…
                    </div>
                  </Match>
                  <Match when={!branches()?.length}>
                    <div class="px-3 py-3 text-[11px] text-muted-foreground">
                      No branches found.
                    </div>
                  </Match>
                  <Match when={branches()}>
                    <Show when={localBranches().length}>
                      <MenuLabel class={branchLabel}>Local Branches</MenuLabel>
                      <fieldset class="min-w-0" aria-label="Local Branches">
                        <For
                          each={localBranches()}
                          keyed={(entry) => entry.name}
                        >
                          {(entry) => (
                            <MenuItem
                              class={branchItem}
                              kind="radio"
                              checked={entry().isHead}
                              disabled={entry().isHead || !!busy()}
                              onSelect={() => {
                                const name = entry().name;
                                void runMutation(
                                  "Checking out…",
                                  async (root, env) => {
                                    await commands.gitCheckoutBranch(
                                      root,
                                      name,
                                      env,
                                    );
                                    return `Checked out ${name}`;
                                  },
                                  "head",
                                );
                              }}
                            >
                              <span class="min-w-0 flex-1 truncate">
                                {entry().name}
                              </span>
                            </MenuItem>
                          )}
                        </For>
                      </fieldset>
                    </Show>
                    <Show when={worktrees().length}>
                      <Show when={localBranches().length}>
                        <MenuSeparator />
                      </Show>
                      <MenuLabel class={branchLabel}>Worktrees</MenuLabel>
                      <fieldset class="min-w-0" aria-label="Worktrees">
                        <For
                          each={worktrees()}
                          keyed={(entry) => entry.worktreePath ?? entry.name}
                        >
                          {(entry) => (
                            <MenuItem
                              class={branchItem}
                              label={entry().name}
                              disabled={
                                !panel().onNavigateToPath ||
                                !entry().worktreePath
                              }
                              onSelect={() => {
                                const path = entry().worktreePath;
                                if (path) panel().onNavigateToPath?.(path);
                              }}
                            >
                              <Icon
                                icon={Folder01Icon}
                                size={14}
                                strokeWidth={1.5}
                                class="shrink-0 text-muted-foreground"
                              />
                              <span class="flex min-w-0 flex-col">
                                <span class="truncate">{entry().name}</span>
                                <Show when={entry().worktreePath}>
                                  <span class="truncate text-[10px] text-muted-foreground">
                                    {entry().worktreePath}
                                  </span>
                                </Show>
                              </span>
                            </MenuItem>
                          )}
                        </For>
                      </fieldset>
                    </Show>
                  </Match>
                </Switch>
              </>
            )}
          </DropdownMenu>
          <Show when={summary()?.ahead}>
            {(count) => (
              <span
                title="Commits ahead"
                class="flex items-center rounded-md border border-border/60 px-1 py-0.5 text-[10px] text-muted-foreground"
              >
                <Icon icon={ArrowUp01Icon} size={9} />
                {count()}
              </span>
            )}
          </Show>
          <Show when={summary()?.behind}>
            {(count) => (
              <span
                title="Commits behind"
                class="flex items-center rounded-md border border-border/60 px-1 py-0.5 text-[10px] text-muted-foreground"
              >
                <Icon icon={ArrowDown01Icon} size={9} />
                {count()}
              </span>
            )}
          </Show>
          <Show when={summary()?.isDetached}>
            <span class="rounded bg-muted/55 px-1.5 py-0.5 text-[10px] font-medium uppercase tracking-wider text-muted-foreground">
              detached
            </span>
          </Show>
        </div>
        <div class="flex shrink-0 items-center gap-0.5">
          <ScmTooltip
            label="Fetch from remote"
            side="bottom"
            size="icon-xs"
            variant="ghost"
            aria-label="Fetch from remote"
            disabled={!!busy() || !hasUpstream()}
            onClick={fetchRemote}
          >
            <Show
              when={busy() === "Fetching…"}
              fallback={<Icon icon={FolderCloudIcon} size={14} />}
            >
              <Spinner class="size-3" />
            </Show>
          </ScmTooltip>
          <ScmTooltip
            label={pullHint()}
            side="bottom"
            size="icon-xs"
            variant="ghost"
            aria-label="Pull (fast-forward)"
            disabled={
              !!busy() || !hasUpstream() || !summary()?.behind || diverged()
            }
            onClick={pull}
          >
            <Show
              when={busy() === "Pulling…"}
              fallback={<Icon icon={Download01Icon} size={14} />}
            >
              <Spinner class="size-3" />
            </Show>
          </ScmTooltip>
          <ScmTooltip
            label="Refresh source control"
            side="bottom"
            size="icon-xs"
            variant="ghost"
            aria-label="Refresh source control"
            disabled={!!busy() || !token()}
            onClick={refresh}
          >
            <Show
              when={busy() === "Refreshing…"}
              fallback={<Icon icon={Refresh01Icon} size={14} />}
            >
              <Spinner class="size-3" />
            </Show>
          </ScmTooltip>
        </div>
      </header>
      <Show when={panel().onOpenHistory}>
        {(open) => (
          <button
            type="button"
            class="flex shrink-0 items-center gap-2 border-b border-border/40 px-3 py-2 text-left text-muted-foreground hover:bg-foreground/[0.04] hover:text-foreground"
            onClick={() =>
              void Promise.resolve(open()()).catch(reportOpenError)
            }
          >
            <Icon icon={GitBranchIcon} size={13} />
            <span class="flex-1 text-xs font-medium">Commit Graph</span>
            <Icon icon={ArrowRight01Icon} size={12} class="opacity-50" />
          </button>
        )}
      </Show>

      <Switch fallback={<PanelCenter title="Loading repository" />}>
        <Match when={summary()?.localError}>
          {(error) => (
            <PanelCenter
              title="Source control error"
              body={error()}
              onRetry={refresh}
            />
          )}
        </Match>
        <Match when={summary() && !summary()?.isLoading}>
          <div class="relative shrink-0 space-y-2 border-b border-border/40 bg-gradient-to-b from-card/65 to-card/30 p-2.5">
            <div class="relative rounded-lg border border-border/70 bg-background/95 shadow-sm">
              <Textarea
                aria-label="Commit message"
                placeholder="Commit message"
                value={message()}
                disabled={!!busy()}
                class="min-h-[72px] resize-none rounded-lg border-0 bg-transparent px-3 pb-7 pr-8 pt-2.5 text-[12.5px] leading-snug shadow-none focus-visible:ring-0"
                onInput={(event) =>
                  editDraft({ message: event.currentTarget.value })
                }
                onKeyDown={(event) => {
                  if (!(event.metaKey || event.ctrlKey) || event.isComposing)
                    return;
                  if (event.key === "Enter" && canCommit()) {
                    event.preventDefault();
                    commit();
                  } else if (event.key.toLowerCase() === "g" && canGenerate()) {
                    event.preventDefault();
                    generateCommitMessage();
                  }
                }}
              />
              <span class="absolute right-1 top-1">
                <ScmTooltip
                  label={generateHint()}
                  side="left"
                  size="icon-xs"
                  variant="ghost"
                  type="button"
                  aria-label="Generate commit message"
                  disabled={!canGenerate()}
                  onClick={generateCommitMessage}
                  class="inline-flex size-6 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-50"
                >
                  <Show
                    when={busy() === "Generating commit message…"}
                    fallback={
                      <Icon
                        icon={AiContentGenerator02Icon}
                        size={14}
                        strokeWidth={1.75}
                      />
                    }
                  >
                    <Spinner class="size-3" />
                  </Show>
                </ScmTooltip>
              </span>
              <span class="pointer-events-none absolute bottom-2.5 left-3 text-[10px] text-muted-foreground">
                {message().length
                  ? `Ch: ${message().length}`
                  : `${IS_MAC ? "⌘↩" : "Ctrl+Enter"} to commit`}
              </span>
            </div>
            <label
              for={amendId}
              class="flex w-fit cursor-pointer items-center gap-2 pl-1 text-[11px] text-muted-foreground"
            >
              <Checkbox
                id={amendId}
                checked={amend()}
                disabled={!!busy()}
                onCheckedChange={(amend) => editDraft({ amend })}
              />
              Amend last commit
            </label>
            <div class="flex min-w-0 items-center gap-1.5 text-[10.5px] text-muted-foreground">
              <span
                aria-hidden="true"
                class={[
                  "size-1.5 shrink-0 rounded-full",
                  canCommit()
                    ? "bg-foreground/80"
                    : summary()?.stagedCount
                      ? "bg-muted-foreground/60"
                      : "bg-muted-foreground/30",
                ]}
              />
              <span class="truncate font-medium text-foreground/85">
                {summary()?.stagedCount
                  ? `${summary()?.stagedCount} ${summary()?.stagedCount === 1 ? "file" : "files"} staged`
                  : "Nothing staged"}
              </span>
              <span class="ml-auto shrink-0 truncate text-muted-foreground/65">
                {summary()?.upstream ?? "No upstream"}
              </span>
            </div>
            <div class="grid grid-cols-2 gap-1.5">
              <ScmTooltip
                label={commitHint()}
                side="bottom"
                wide
                type="button"
                size="xs"
                class="h-7 text-[11.5px] font-semibold shadow-sm"
                disabled={!canCommit()}
                onClick={commit}
              >
                {busy() === "Committing…" || busy() === "Amending…"
                  ? busy()
                  : amend()
                    ? "Amend"
                    : "Commit"}
              </ScmTooltip>
              <ScmTooltip
                label={pushHint()}
                side="bottom"
                wide
                wrap
                type="button"
                size="xs"
                variant="secondary"
                class="h-7 text-[11.5px]"
                disabled={
                  !!busy() ||
                  !hasUpstream() ||
                  !!summary()?.behind ||
                  summary()?.isDetached
                }
                onClick={push}
              >
                {busy() === "Pushing…" ? busy() : "Push"}
              </ScmTooltip>
            </div>
            <Show when={busy()}>
              {(activity) => (
                <div
                  role="status"
                  class="flex items-center gap-1.5 text-[11px] text-muted-foreground"
                >
                  <Spinner class="size-3" />
                  {activity()}
                </div>
              )}
            </Show>
            <Show when={status()}>
              {(item) => (
                <div
                  role={item().kind === "error" ? "alert" : "status"}
                  class={[
                    "break-words text-[11px]",
                    item().kind === "error"
                      ? "text-destructive"
                      : "text-muted-foreground",
                    item() === feedback() &&
                      "motion-safe:animate-out motion-safe:fade-out-0 motion-safe:fill-mode-forwards motion-safe:delay-[3600ms] motion-safe:duration-300",
                  ]}
                >
                  {item().text}
                </div>
              )}
            </Show>
          </div>
          <Show when={summary()?.truncated}>
            <p class="px-3 py-1 text-[11px] text-muted-foreground">
              Showing a limited set of changed files.
            </p>
          </Show>
          <Show when={diverged()}>
            <p class="mx-2 mt-1 rounded-md border border-border/60 bg-foreground/[0.04] px-2 py-1.5 text-[10.5px] text-muted-foreground">
              Diverged from upstream — resolve in terminal
            </p>
          </Show>
          <Show
            when={files().length}
            fallback={
              <div class="flex min-h-0 flex-1 flex-col items-center justify-center gap-1.5 px-4 text-center">
                <div class="flex size-8 items-center justify-center rounded-full border border-border/55 text-muted-foreground">
                  <Icon
                    icon={CheckmarkCircle01Icon}
                    size={16}
                    strokeWidth={1.6}
                  />
                </div>
                <div class="text-[12px] font-medium text-foreground">
                  Working tree clean
                </div>
                <div class="text-[10.5px] leading-snug text-muted-foreground">
                  on{" "}
                  <span class="font-mono text-foreground/80">
                    {repoLabel()}
                  </span>
                </div>
              </div>
            }
          >
            <ChangedFiles
              repoRoot={repo()}
              workspace={workspace()}
              files={files()}
              selected={selected()}
              busy={!!busy()}
              truncated={!!summary()?.truncated}
              onStage={stage}
              onRefresh={refresh}
              onDiscard={(files) => setDiscard(files)}
              onOpen={openDiff}
              onHunks={setHunkTarget}
              onOpenFile={panel().onOpenFile}
              onError={reportOpenError}
            />
          </Show>
        </Match>
      </Switch>

      <Show when={discard()} keyed>
        {(files) => (
          <AlertDialog
            title="Discard changes?"
            description={
              files.length === 1
                ? `Discard changes in “${files[0].path}”? This cannot be undone.`
                : `Discard unstaged changes in ${files.length} files? This cannot be undone.`
            }
            onDismiss={() => setDiscard(undefined)}
          >
            <div class="flex justify-end gap-2">
              <Button
                size="sm"
                variant="outline"
                data-dialog-initial-focus
                onClick={() => setDiscard(undefined)}
              >
                Cancel
              </Button>
              <Button
                size="sm"
                variant="destructive"
                onClick={() => confirmDiscard(files)}
              >
                Discard
              </Button>
            </div>
          </AlertDialog>
        )}
      </Show>
      <Show when={hunkTarget()} keyed>
        {(target) => (
          <HunkDialog
            repoRoot={repo()}
            workspace={workspace()}
            target={target}
            onDismiss={() => setHunkTarget(undefined)}
          />
        )}
      </Show>
    </>
  );
}
