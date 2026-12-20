import {
  commands,
  type EditorTheme,
  type GitDiffContentResult,
  type Tab,
  type WorkspaceEnv,
} from "@/core/commands";
import { resolveLanguage } from "@/features/editor";
import { Badge } from "@/ui/badge";
import { ScrollArea } from "@/ui/scroll-area";
import { Spinner } from "@/ui/spinner";
import type { Extension } from "@codemirror/state";
import {
  createEffect,
  createMemo,
  createSignal,
  Match,
  Show,
  Switch,
} from "solid-js";
import { MergeEditor } from "./MergeEditor";
import { watchWorkingDiff } from "./workingDiffWatch";

type GitTab = Extract<Tab, { kind: "git-diff" | "git-commit-file" }>;
type LoadedDiff = GitDiffContentResult & { language: Extension | null };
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

export function GitDiffPane(props: {
  tab: GitTab;
  env: WorkspaceEnv | null;
  editorTheme: EditorTheme;
  editorFontSize?: number;
}) {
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

  const source = createMemo(
    () => {
      const tab = props.tab;
      return {
        kind: tab.kind,
        path: tab.path,
        originalPath: tab.originalPath ?? null,
        repoRoot: tab.repoRoot,
        revision: tab.kind === "git-diff" ? tab.mode : tab.sha,
        env: props.env,
      };
    },
    {
      equals: (a, b) =>
        a.kind === b.kind &&
        a.path === b.path &&
        a.originalPath === b.originalPath &&
        a.repoRoot === b.repoRoot &&
        a.revision === b.revision &&
        a.env?.kind === b.env?.kind &&
        (a.env?.kind !== "wsl" ||
          (b.env?.kind === "wsl" && a.env.distro === b.env.distro)),
    },
  );

  createEffect(
    source,
    ({ kind, path, originalPath, repoRoot, revision, env }) => {
      let current = true;
      let pending = false;
      let dirty = false;
      let language: Extension | null | undefined;
      setState({ kind: "loading" });

      async function read(kinds?: readonly string[]) {
        if (
          kinds?.every(
            (kind) =>
              kind === "refs" || (revision === "+" && kind === "worktree"),
          )
        )
          return;
        if (pending) {
          dirty = true;
          return;
        }
        pending = true;
        try {
          const diff = await (kind === "git-diff"
            ? commands.gitDiffContent(
                repoRoot,
                path,
                revision === "+",
                originalPath,
                env,
              )
            : commands.gitCommitFileDiff(
                repoRoot,
                revision,
                path,
                originalPath,
                env,
              ));
          if (!current || dirty) return;
          if (language === undefined && !fallbackLabel(diff))
            language =
              (await resolveLanguage(path).catch(() => null))?.ext ?? null;
          if (current && !dirty)
            setState({
              kind: "ready",
              diff: { ...diff, language: language ?? null },
            });
        } catch (failure) {
          if (!current || dirty) return;
          const message =
            typeof failure === "object" &&
            failure !== null &&
            "message" in failure
              ? String(failure.message)
              : String(failure);
          setState({ kind: "error", message });
        } finally {
          pending = false;
          if (current && dirty) {
            dirty = false;
            void read();
          }
        }
      }

      const release =
        kind === "git-diff" ? watchWorkingDiff(repoRoot, env, read) : undefined;
      if (!release) void read();
      return () => {
        current = false;
        release?.();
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
                <MergeEditor
                  contents={loaded()}
                  editorTheme={props.editorTheme}
                />
              </Show>
            )}
          </Match>
        </Switch>
      </div>
    </div>
  );
}
