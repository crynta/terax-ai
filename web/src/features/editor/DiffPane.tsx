import { useTopic } from "@/core/state";
import { CodeEditor } from "@/features/editor/CodeEditor";
import { useEditorPreferences } from "@/features/editor/editorPreferences";
import {
  bindDiffSearch,
  type DiffSearchProps,
  revealDiffMatch,
} from "@/features/editor/lib/diffSearch";
import type { PaneContentData } from "@/features/panes";
import { Badge } from "@/ui/badge";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { presentableDiff, unifiedMergeView } from "@codemirror/merge";
import type { Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { Cancel01Icon, Tick02Icon } from "@hugeicons/core-free-icons";
import { resolveLanguage } from "@/features/editor/lib/languageResolver";
import { createEffect, createMemo, createSignal, Show } from "solid-js";

type AiTab = PaneContentData<"ai-diff">["tab"];

const aiTheme = EditorView.theme({
  ".cm-changedText": { background: "#88ff881a !important" },
});

function MergeEditor(
  props: DiffSearchProps & {
    path: string;
    original: string;
    modified: string;
  },
) {
  const preferences = useEditorPreferences();
  const bindSearch = bindDiffSearch(props);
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
    revealDiffMatch,
    aiTheme,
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
        onViewChange={bindSearch}
        extension={extensions()}
      />
    </Show>
  );
}

function Stats(props: { added: number; removed: number }) {
  return (
    <span class="flex shrink-0 items-center gap-1.5 text-[10.5px] tabular-nums">
      <span class="text-emerald-600 dark:text-emerald-400">+{props.added}</span>
      <span class="text-rose-600 dark:text-rose-400">−{props.removed}</span>
    </span>
  );
}

type Review = (approvalId: string, approved: boolean) => Promise<void>;

export function AiDiffPane(
  props: DiffSearchProps & { tab: AiTab; review?: Review },
) {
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
              registerCapabilities={props.registerCapabilities}
              path={props.tab.path}
              original={data().originalContent}
              modified={data().proposedContent}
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
