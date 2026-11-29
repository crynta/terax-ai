import {
  commands,
  type GitDiffContentResult,
  type WorkspaceEnv,
} from "@/core/commands";
import { useTopic } from "@/core/state";
import { CodeEditor } from "@/features/editor/CodeEditor";
import { useEditorPreferences } from "@/features/editor/editorPreferences";
import type { PaneContentData } from "@/features/panes/PaneContent";
import { Badge } from "@/ui/badge";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { ScrollArea } from "@/ui/scroll-area";
import { Spinner } from "@/ui/spinner";
import { presentableDiff, unifiedMergeView } from "@codemirror/merge";
import type { Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { Cancel01Icon, Tick02Icon } from "@hugeicons/core-free-icons";
import { resolveLanguage } from "@shared/modules/editor/lib/languageResolver";
import { createEffect, createMemo, createSignal, Show } from "solid-js";

type GitTab = PaneContentData<"git-diff" | "git-commit-file">["tab"];
type AiTab = PaneContentData<"ai-diff">["tab"];

const DIFF_THEME = EditorView.theme({
  "&.cm-merge-b .cm-changedText, .cm-changedText": {
    background: "rgba(110, 200, 120, 0.20) !important",
    borderRadius: "3px",
    padding: "0 1px",
  },
  ".cm-deletedChunk .cm-deletedText, &.cm-merge-b .cm-deletedText": {
    background: "rgba(220, 90, 90, 0.22) !important",
    borderRadius: "3px",
    padding: "0 1px",
  },
  "&.cm-merge-b .cm-changedLine, .cm-changedLine, .cm-inlineChangedLine": {
    backgroundColor: "rgba(110, 200, 120, 0.05) !important",
  },
  ".cm-deletedChunk": {
    backgroundColor: "rgba(220, 90, 90, 0.05) !important",
    paddingTop: "1px",
    paddingBottom: "1px",
  },
  "&.cm-merge-b .cm-changedLineGutter, .cm-changedLineGutter": {
    background: "rgba(110, 200, 120, 0.55) !important",
  },
  ".cm-deletedLineGutter, &.cm-merge-a .cm-changedLineGutter": {
    background: "rgba(220, 90, 90, 0.5) !important",
  },
  ".cm-changeGutter": {
    width: "2px !important",
    paddingLeft: "0 !important",
  },
  ".cm-collapsedLines": {
    backgroundColor: "transparent",
    color: "var(--muted-foreground, #9ca3af)",
    fontSize: "10.5px",
    padding: "2px 8px",
    opacity: 0.7,
  },
});

const aiTheme = EditorView.theme({
  ".cm-changedText": { background: "#88ff881a !important" },
});

function MergeEditor(props: {
  path: string;
  original: string;
  modified: string;
  ai?: boolean;
}) {
  const preferences = useEditorPreferences();
  const [language, setLanguage] = createSignal<{ ext: Extension }>();
  createEffect(
    () => props.path,
    (path) => {
      let active = true;
      setLanguage(undefined);
      void resolveLanguage(path)
        .catch(() => null)
        .then((result) => {
          if (active) setLanguage({ ext: result?.ext ?? [] });
        });
      return () => {
        active = false;
      };
    },
  );
  const extensions = createMemo(() => [
    language()?.ext ?? [],
    unifiedMergeView({
      original: props.original,
      mergeControls: false,
      highlightChanges: true,
      gutter: true,
      syntaxHighlightDeletions: true,
      collapseUnchanged: { margin: 3, minSize: 6 },
    }),
    props.ai ? aiTheme : DIFF_THEME,
  ]);
  return (
    <Show when={language()}>
      <CodeEditor
        path={props.path}
        content={props.modified}
        size={props.modified.length}
        syntax={false}
        preferences={preferences()}
        readOnly
        extension={extensions()}
      />
    </Show>
  );
}

function patchStats(patch: string) {
  let added = 0;
  let removed = 0;
  for (const line of patch.split("\n")) {
    if (line.startsWith("+") && !line.startsWith("+++ ")) added++;
    else if (line.startsWith("-") && !line.startsWith("--- ")) removed++;
  }
  return { added, removed };
}

function Stats(props: { added: number; removed: number }) {
  return (
    <span class="flex shrink-0 items-center gap-1.5 text-[10.5px] tabular-nums">
      <span class="text-emerald-600 dark:text-emerald-400">+{props.added}</span>
      <span class="text-rose-600 dark:text-rose-400">−{props.removed}</span>
    </span>
  );
}

export function GitDiffPane(props: { tab: GitTab; workspace?: WorkspaceEnv }) {
  const [result, setResult] = createSignal<GitDiffContentResult>();
  const [error, setError] = createSignal<string>();
  createEffect(
    () => {
      const tab = props.tab;
      return [
        tab.kind,
        tab.repoRoot,
        tab.path,
        tab.originalPath ?? null,
        tab.kind === "git-diff" ? tab.mode : tab.sha,
        props.workspace ?? null,
      ] as const;
    },
    ([kind, root, path, original, revision, env]) => {
      let active = true;
      setResult(undefined);
      setError(undefined);
      const request =
        kind === "git-diff"
          ? commands.gitDiffContent(root, path, revision === "+", original, env)
          : commands.gitCommitFileDiff(root, revision, path, original, env);
      void request.then(
        (value) => {
          if (active) setResult(value);
        },
        (reason) => {
          if (active) setError(String(reason));
        },
      );
      return () => {
        active = false;
      };
    },
  );
  const fallback = createMemo(() => {
    const data = result();
    if (data?.isBinary) return "Binary / patch fallback";
    if (
      data &&
      (data.truncated ||
        Math.max(data.originalContent.length, data.modifiedContent.length) >
          256 * 1024)
    )
      return "Large file / patch view";
  });
  const stats = createMemo(() =>
    patchStats(fallback() ? (result()?.fallbackPatch ?? "") : ""),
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
          <span class="truncate max-w-80 font-mono">{props.tab.repoRoot}</span>
          <Show when={fallback()}>
            <Stats {...stats()} />
          </Show>
        </div>
      </div>
      <div class="min-h-0 flex-1 overflow-hidden">
        <Show
          when={result()}
          fallback={
            <div class="flex h-full items-center justify-center gap-2 text-[11px] text-muted-foreground">
              <Show
                when={error()}
                fallback={
                  <>
                    <Spinner class="size-3" /> Loading diff…
                  </>
                }
              >
                {(reason) => (
                  <span class="text-destructive" role="alert">
                    {reason()}
                  </span>
                )}
              </Show>
            </div>
          }
        >
          {(data) => (
            <Show
              when={!fallback()}
              fallback={
                <ScrollArea class="h-full">
                  <pre class="min-h-full whitespace-pre-wrap wrap-break-word p-4 font-mono text-[12px] leading-relaxed text-muted-foreground">
                    {data().fallbackPatch ||
                      "Diff preview is not available for this file."}
                  </pre>
                </ScrollArea>
              }
            >
              <MergeEditor
                path={props.tab.path}
                original={data().originalContent}
                modified={data().modifiedContent}
              />
            </Show>
          )}
        </Show>
      </div>
    </div>
  );
}

type Review = (approvalId: string, approved: boolean) => Promise<void>;

export function AiDiffPane(props: { tab: AiTab; review?: Review }) {
  const content = createMemo(
    () =>
      useTopic(`workspace-diff:${props.tab.id}`) as {
        value?: { originalContent: string; proposedContent: string };
      },
  );
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const stats = createMemo(() => {
    const body = content().value;
    let added = 0;
    let removed = 0;
    if (body)
      for (const c of presentableDiff(
        body.originalContent,
        body.proposedContent,
      )) {
        added += changedLines(body.proposedContent, c.fromB, c.toB);
        removed += changedLines(body.originalContent, c.fromA, c.toA);
      }
    return { added, removed };
  });
  async function decide(approved: boolean) {
    if (!props.review || busy()) return;
    setBusy(true);
    setError("");
    try {
      await props.review(props.tab.approvalId, approved);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }
  return (
    <div class="flex h-full min-h-0 flex-col bg-background">
      <div class="flex h-9 shrink-0 items-center justify-between gap-2 border-b border-border/60 px-3">
        <div class="flex min-w-0 items-center gap-2">
          <Badge
            class="text-[11px] px-2.5 py-2.5"
            variant={
              props.tab.status === "pending"
                ? "outline"
                : props.tab.status === "approved"
                  ? "secondary"
                  : "destructive"
            }
          >
            {
              {
                pending: "Pending review",
                approved: "Applied",
                rejected: "Rejected",
              }[props.tab.status]
            }
          </Badge>
          <Show when={props.tab.isNewFile}>
            <span class="shrink-0 rounded-full border border-border/60 bg-accent/40 px-1.5 py-0.5 text-[10px] font-medium uppercase tracking-wide text-muted-foreground">
              New file
            </span>
          </Show>
          <span
            class="truncate font-mono text-[11px] text-muted-foreground"
            title={props.tab.path}
          >
            {props.tab.path}
          </span>
          <Stats {...stats()} />
        </div>
        <Show when={props.tab.status === "pending"}>
          <div
            class="flex shrink-0 items-center gap-1.5"
            title={
              props.review ? undefined : "Waiting for the assistant runtime"
            }
          >
            <Button
              size="sm"
              class="h-7 gap-1.5"
              disabled={!props.review || busy() || !content().value}
              onClick={() => void decide(true)}
            >
              <Icon icon={Tick02Icon} size={13} />
              Accept
            </Button>
            <Button
              size="sm"
              variant="ghost"
              class="h-7 gap-1.5"
              disabled={!props.review || busy() || !content().value}
              onClick={() => void decide(false)}
            >
              <Icon icon={Cancel01Icon} size={13} />
              Reject
            </Button>
          </div>
        </Show>
      </div>
      <Show when={error()}>
        <p role="alert" class="text-xs text-destructive">
          {error()}
        </p>
      </Show>
      <div class="min-h-0 flex-1 overflow-hidden">
        <Show when={content().value}>
          {(data) => (
            <MergeEditor
              path={props.tab.path}
              original={data().originalContent}
              modified={data().proposedContent}
              ai
            />
          )}
        </Show>
      </div>
    </div>
  );
}

function changedLines(text: string, from: number, to: number) {
  if (from === to) return 0;
  let lines = 1;
  for (let i = from; i < to - 1; i++) if (text.charCodeAt(i) === 10) lines++;
  return lines;
}
