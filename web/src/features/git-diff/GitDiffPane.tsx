import {
  commands,
  type EditorTheme,
  type GitDiffContentResult,
  type Tab,
  type WorkspaceEnv,
} from "@/core/commands";
import { onRepositoryChanged } from "@/core/gitChanges";
import { resolveLanguage } from "@/features/editor";
import { useEditorTheme } from "@/features/editor/editorPreferences";
import {
  type DiffSearchProps,
  MergeEditor,
} from "@/features/editor/MergeEditor";
import { Badge } from "@/ui/badge";
import { ScrollArea } from "@/ui/scroll-area";
import { Spinner } from "@/ui/spinner";
import type { Extension } from "@codemirror/state";
import { listen } from "@tauri-apps/api/event";
import {
  createEffect,
  createMemo,
  createSignal,
  Match,
  onCleanup,
  Show,
  Switch,
  untrack,
} from "solid-js";

type GitTab = Extract<Tab, { kind: "git-diff" | "git-commit-file" }>;
type LoadedDiff = GitDiffContentResult & { language: Extension | null };
type GitChange = { repo: string };
type State =
  | { kind: "loading" }
  | { kind: "error"; message: string }
  | { kind: "ready"; diff: LoadedDiff };

const LARGE_FILE_THRESHOLD = 256 * 1024;

function fallbackLabel(diff: GitDiffContentResult): string | undefined {
  if (diff.isBinary) return "Binary / patch fallback";
  if (
    diff.truncated ||
    Math.max(diff.originalContent.length, diff.modifiedContent.length) >
      LARGE_FILE_THRESHOLD
  )
    return "Large file / patch view";
}

function diffCounts(patch: string) {
  let added = 0;
  let removed = 0;
  let inHunk = false;
  for (let start = 0; start < patch.length; ) {
    if (patch.startsWith("@@ ", start)) inHunk = true;
    else if (patch.startsWith("diff ", start)) inHunk = false;
    else if (inHunk) {
      if (patch[start] === "+") added++;
      else if (patch[start] === "-") removed++;
    }
    const end = patch.indexOf("\n", start);
    if (end === -1) break;
    start = end + 1;
  }
  return { added, removed };
}

export function GitDiffPane(
  props: DiffSearchProps & {
    tab: GitTab;
    env: WorkspaceEnv | null;
    editorTheme: EditorTheme;
    editorFontSize?: number;
  },
) {
  const [repoRevision, setRepoRevision] = createSignal(0);
  createEffect(
    () => {
      const tab = props.tab;
      return tab.kind === "git-diff"
        ? { repo: tab.repoRoot, env: props.env }
        : null;
    },
    (scope) => {
      if (!scope) return;
      const { repo, env } = scope;
      let disposed = false;
      let unlisten: (() => void) | undefined;
      let watchKey: string | undefined;
      let watchFallback = true;
      const refresh = () => {
        if (!disposed) setRepoRevision((revision) => revision + 1);
      };
      const onFocus = () => {
        if (watchFallback) refresh();
      };
      const releaseListener = () => {
        unlisten?.();
        unlisten = undefined;
      };
      window.addEventListener("focus", onFocus);
      void listen<GitChange>("terax:git-changed", ({ payload }) => {
        if (payload.repo === watchKey) refresh();
      })
        .then(async (stop) => {
          if (disposed) {
            stop();
            return;
          }
          unlisten = stop;
          const watch = await commands.gitWatch(repo, env);
          watchFallback = !watch.watching || watch.truncated;
          if (!watch.watching) return releaseListener();
          if (disposed) {
            await commands.gitUnwatch(watch.repo);
            return;
          }
          watchKey = watch.repo;
        })
        .catch(releaseListener);
      return () => {
        disposed = true;
        window.removeEventListener("focus", onFocus);
        releaseListener();
        if (watchKey) void commands.gitUnwatch(watchKey).catch(() => {});
      };
    },
  );
  onCleanup(
    onRepositoryChanged((repoRoot, env) => {
      untrack(() => {
        const workspace = props.env;
        if (
          props.tab.kind === "git-diff" &&
          props.tab.repoRoot === repoRoot &&
          (workspace?.kind === "wsl" ? workspace.distro : undefined) ===
            (env?.kind === "wsl" ? env.distro : undefined)
        )
          setRepoRevision((revision) => revision + 1);
      });
    }),
  );
  const [state, setState] = createSignal<State>({ kind: "loading" });
  const result = () => {
    const value = state();
    return value.kind === "ready" ? value.diff : undefined;
  };
  const error = () => {
    const value = state();
    return value.kind === "error" ? value.message : undefined;
  };
  const fallback = createMemo(() => {
    const diff = result();
    return diff && fallbackLabel(diff);
  });
  const stats = createMemo(() =>
    diffCounts(fallback() ? (result()?.fallbackPatch ?? "") : ""),
  );

  createEffect(
    () => {
      const { kind, path, originalPath, repoRoot } = props.tab;
      if (kind === "git-diff") repoRevision();
      const revision =
        props.tab.kind === "git-diff" ? props.tab.mode : props.tab.sha;
      return { kind, path, originalPath, repoRoot, revision, env: props.env };
    },
    ({ kind, path, originalPath, repoRoot, revision, env }) => {
      let current = true;
      setState({ kind: "loading" });
      const request =
        kind === "git-diff"
          ? commands.gitDiffContent(
              repoRoot,
              path,
              revision === "+",
              originalPath ?? null,
              env,
            )
          : commands.gitCommitFileDiff(
              repoRoot,
              revision,
              path,
              originalPath ?? null,
              env,
            );
      void request.then(
        async (diff) => {
          if (!current) return;
          const language = fallbackLabel(diff)
            ? null
            : await resolveLanguage(path).catch(() => null);
          if (current)
            setState({
              kind: "ready",
              diff: { ...diff, language: language?.ext ?? null },
            });
        },
        (failure: unknown) => {
          if (!current) return;
          const message =
            typeof failure === "object" &&
            failure !== null &&
            "message" in failure
              ? String(failure.message)
              : String(failure);
          setState({ kind: "error", message });
        },
      );
      return () => {
        current = false;
      };
    },
  );

  return (
    <div class="flex h-full min-h-0 flex-col bg-background">
      <div class="flex h-10 shrink-0 items-center justify-between gap-3 border-b border-border/60 px-3">
        <div class="flex min-w-0 items-center gap-2">
          <Badge variant="outline" class="text-[10px] uppercase tracking-wide">
            {props.tab.kind === "git-diff"
              ? props.tab.mode
              : props.tab.shortSha}
          </Badge>
          <Show when={fallback()}>
            {(label) => (
              <Badge variant="secondary" class="text-[10px]">
                {label()}
              </Badge>
            )}
          </Show>
          <span
            class="truncate font-mono text-[11px] text-muted-foreground"
            title={props.tab.path}
          >
            {props.tab.path}
          </span>
        </div>
        <div class="flex shrink-0 items-center gap-3 text-[10.5px] tabular-nums text-muted-foreground">
          <span class="max-w-80 truncate font-mono">{props.tab.repoRoot}</span>
          <Show when={fallback()}>
            <span class="text-emerald-600 dark:text-emerald-400">
              +{stats().added}
            </span>
            <span class="text-rose-600 dark:text-rose-400">
              −{stats().removed}
            </span>
          </Show>
        </div>
      </div>
      <div
        class="min-h-0 flex-1 overflow-hidden"
        style={{
          "--editor-font-size": props.editorFontSize
            ? `${props.editorFontSize}px`
            : undefined,
        }}
      >
        <Switch
          fallback={
            <div class="flex h-full items-center justify-center gap-2 text-[11px] text-muted-foreground">
              <Spinner class="size-3" />
              Loading diff…
            </div>
          }
        >
          <Match when={error()}>
            <div
              role="alert"
              class="flex h-full items-center justify-center px-6 text-center text-[11.5px] text-destructive"
            >
              {error()}
            </div>
          </Match>
          <Match when={result()}>
            {(loaded) => (
              <Show
                when={!fallback()}
                fallback={
                  <ScrollArea class="h-full">
                    <pre class="min-h-full whitespace-pre-wrap wrap-break-word p-4 font-mono text-[12px] leading-relaxed text-muted-foreground">
                      {loaded().fallbackPatch ||
                        "Diff preview is not available for this file."}
                    </pre>
                  </ScrollArea>
                }
              >
                <Show when={loaded()} keyed={true}>
                  {(contents: LoadedDiff) => {
                    const theme = useEditorTheme(() => props.editorTheme);
                    return (
                      <MergeEditor
                        registerCapabilities={props.registerCapabilities}
                        contents={contents}
                        theme={theme()}
                      />
                    );
                  }}
                </Show>
              </Show>
            )}
          </Match>
        </Switch>
      </div>
    </div>
  );
}
