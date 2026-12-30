import { commands, type Settings_Serialize } from "@/core/commands";
import { errorText } from "@/core/errorText";
import { parentDir } from "@/core/pathParent";
import { IS_WINDOWS } from "@/core/platform";
import { useTopic } from "@/core/state";
import { isMarkdownPath } from "@/core/utils";
import { CodeEditor, SYNTAX_MAX_BYTES } from "@/features/editor/CodeEditor";
import type {
  createFileDocument,
  DocumentConflict,
  DocumentState,
} from "@/features/editor/document";
import { useEditorPreferences } from "@/features/editor/editorPreferences";
import {
  buildFormatterCommand,
  resolveFormatter,
} from "@/features/editor/formatterConfig";
import { createEditorLsp } from "@/features/lsp";
import { Button } from "@/ui/button";
import { Dialog } from "@/ui/dialog";
import { Input } from "@/ui/input";
import { MarkdownViewToggle } from "@/ui/MarkdownViewToggle";
import { toast } from "@/ui/toast";
import { startCompletion } from "@codemirror/autocomplete";
import { redo, undo } from "@codemirror/commands";
import {
  diagnosticCount,
  forEachDiagnostic,
  setDiagnosticsEffect,
} from "@codemirror/lint";
import {
  findNext,
  findPrevious,
  getSearchQuery,
  openSearchPanel,
  SearchQuery,
  setSearchQuery,
} from "@codemirror/search";
import { EditorView } from "@codemirror/view";
import {
  createEffect,
  createMemo,
  createSignal,
  onSettled,
  Show,
} from "solid-js";
import type {
  FilePaneProps,
  PendingJump,
  TextPaneRuntime,
} from "./filePaneTypes";
import type { createInlineCompletion } from "./inlineCompletion";

type TextFileProps = FilePaneProps & {
  text: Extract<DocumentState, { kind: "text" }>;
  dirty: boolean;
  conflict: DocumentConflict | null;
  document(): ReturnType<typeof createFileDocument> | undefined;
  takePendingJump(): PendingJump | undefined;
  deferJump(line: number, column?: number, focus?: boolean): void;
  bindTextRuntime(runtime: TextPaneRuntime): () => void;
  reportError(error: unknown): void;
};

export function TextFilePane(props: TextFileProps) {
  const prefs = useTopic("settings") as { value?: Settings_Serialize };
  const preferences = useEditorPreferences();
  const [langId, setLangId] = createSignal<string | null>(null);
  const [savingAs, setSavingAs] = createSignal(false);
  const [copyError, setCopyError] = createSignal("");
  const [diagnostics, setDiagnostics] = createSignal({
    errors: 0,
    warnings: 0,
  });
  const path = () => props.tab.path;
  const name = () => path().split(/[\\/]/).pop() ?? path();
  const dirty = () => props.dirty;
  const conflict = () => props.conflict;
  const cannotPreview = () => dirty() || props.tab.dirty;
  const reportError = (error: unknown) => props.reportError(error);
  const lsp = createEditorLsp(() => ({
    tabId: props.tab.id,
    path: path(),
    langId: langId(),
    ready: props.text.size <= SYNTAX_MAX_BYTES,
    environment: props.workspace,
    settings: prefs.value,
    navigate: (target, line, column) =>
      void props.onOpenFile?.(target, line, column),
  }));
  const [inline, setInline] =
    createSignal<ReturnType<typeof createInlineCompletion>>();
  createEffect(
    () =>
      props.visible &&
      prefs.value?.autocompleteEnabled &&
      props.text.size <= SYNTAX_MAX_BYTES
        ? props.completeInline
        : undefined,
    (request) => {
      let current = true;
      setInline(undefined);
      if (request)
        void import("./inlineCompletion")
          .then(({ createInlineCompletion }) => {
            if (current)
              setInline(
                createInlineCompletion({
                  request,
                  trigger: () => prefs.value?.autocompleteTrigger ?? "auto",
                  path,
                  language: langId,
                }),
              );
          })
          .catch((error) =>
            toast.error("Could not load inline completion", {
              description: errorText(error),
            }),
          );
      return () => {
        current = false;
      };
    },
  );
  let view: EditorView | null = null;
  let copySubmitting = false;
  let writtenCopy: string | undefined;
  let saveTask:
    | { file: ReturnType<typeof createFileDocument>; task: Promise<void> }
    | undefined;

  createEffect(path, () => {
    setSavingAs(false);
    writtenCopy = undefined;
  });
  onSettled(() => {
    const releaseCapabilities = props.bindTextRuntime({
      autoSaveDelay: () =>
        prefs.value?.editorAutoSave ? prefs.value.editorAutoSaveDelay : null,
      saved: lsp.saved,
      capabilities: {
        search: {
          kind: "editor",
          setQuery(query) {
            updateQuery(query);
            if (view && query) findNext(view);
          },
          clearQuery: () => updateQuery(""),
          findNext(query) {
            updateQuery(query);
            if (view) findNext(view);
          },
          findPrevious(query) {
            updateQuery(query);
            if (view) findPrevious(view);
          },
          focus: () => view?.focus(),
        },
        selection: () => {
          if (!view) return null;
          const { from, to } = view.state.selection.main;
          return from === to ? null : view.state.sliceDoc(from, to);
        },
        openSearch: () => {
          if (view) openSearchPanel(view);
        },
        undo: () => {
          if (view) undo(view);
        },
        redo: () => {
          if (view) redo(view);
        },
        save: () => save(),
        saveAs: () => {
          if (props.onOpenFile) {
            writtenCopy = undefined;
            setCopyError("");
            setSavingAs(true);
          }
        },
        jumpTo,
        diagnostics,
        get aiComplete() {
          const completion = inline();
          return completion
            ? () => {
                if (view) completion.trigger(view);
              }
            : undefined;
        },
        codeComplete: () => {
          view?.focus();
          if (view) startCompletion(view);
        },
      },
    });
    return releaseCapabilities;
  });

  function updateQuery(query: string) {
    if (view && getSearchQuery(view.state).search !== query)
      view.dispatch({
        effects: setSearchQuery.of(new SearchQuery({ search: query })),
      });
  }

  function jumpTo(line: number, column?: number, focus = true) {
    if (!view) {
      props.deferJump(line, column, focus);
      return;
    }
    props.takePendingJump();
    const row = view.state.doc.line(
      Math.max(1, Math.min(line, view.state.doc.lines)),
    );
    const anchor =
      row.from + Math.max(0, Math.min((column ?? 1) - 1, row.length));
    view.dispatch({
      selection: { anchor },
      effects: EditorView.scrollIntoView(anchor, { y: "center" }),
    });
    if (focus && foreground()) view.focus();
  }

  const foreground = () => props.visible && props.focused !== false;
  function focusOnReveal() {
    if (
      !document.activeElement?.closest(
        '[role="tablist"],.card-header,[role="dialog"]',
      )
    )
      view?.focus();
  }
  createEffect(foreground, (visible) => {
    if (visible) focusOnReveal();
    else setSavingAs(false);
  });

  function viewChanged(next: EditorView | null) {
    view = next;
    if (!next) setDiagnostics({ errors: 0, warnings: 0 });
    if (!next) return;
    const pendingJump = props.takePendingJump();
    if (pendingJump)
      jumpTo(pendingJump.line, pendingJump.column, pendingJump.focus);
    else if (foreground()) focusOnReveal();
  }

  const diagnosticCounts = EditorView.updateListener.of((update) => {
    if (
      diagnosticCount(update.startState) === diagnosticCount(update.state) &&
      !update.transactions.some((transaction) =>
        transaction.effects.some((effect) => effect.is(setDiagnosticsEffect)),
      )
    )
      return;
    let errors = 0;
    let warnings = 0;
    forEachDiagnostic(update.state, (diagnostic) => {
      if (diagnostic.severity === "error") errors++;
      if (diagnostic.severity === "warning") warnings++;
    });
    setDiagnostics((old) =>
      old.errors === errors && old.warnings === warnings
        ? old
        : { errors, warnings },
    );
  });

  const editorExtension = createMemo(() => {
    return [diagnosticCounts, lsp.extension() ?? [], inline()?.extension ?? []];
  });

  function save(overwrite = false) {
    const file = props.document();
    if (!file) return Promise.resolve();
    const source = path();
    const environment = props.workspace ?? null;
    if (saveTask?.file === file) return saveTask.task;
    const task = (async () => {
      file.cancelAutosave();
      const settings = prefs.value;
      const formatter =
        !overwrite && settings?.editorFormatOnSave
          ? resolveFormatter(langId(), settings)
          : undefined;
      if (view && formatter === "lsp") {
        try {
          const result = await lsp.format(view);
          if (result === "unsupported")
            toast.warning("Format on save skipped", {
              id: `format-unsupported:${path()}`,
              description: "The language server cannot format this file.",
            });
        } catch (error) {
          toast.error("Could not format this file", {
            description: errorText(error),
          });
        }
      }
      if (props.document() !== file) return;
      await file.save(
        overwrite,
        formatter && formatter !== "lsp"
          ? async () => {
              const windows = IS_WINDOWS && environment?.kind !== "wsl";
              const command = buildFormatterCommand(
                formatter,
                source,
                settings?.editorCustomFormatCommand ?? "",
                windows,
              );
              try {
                if (!command)
                  throw new Error(
                    settings?.editorCustomFormatCommand?.trim()
                      ? "Use {file} in a literal argument and close all quotes."
                      : "No custom format command configured in Settings.",
                  );
                const result = await commands.shellRunCommand(
                  command,
                  parentDir(source, windows),
                  20,
                  environment,
                  windows,
                );
                if (result.timed_out) throw new Error(`${formatter} timed out`);
                if (result.exit_code !== 0)
                  throw new Error(
                    result.stderr.trim().slice(-300) || `${formatter} failed`,
                  );
              } catch (error) {
                toast.error(`${formatter} format failed`, {
                  description: errorText(error),
                });
              }
            }
          : undefined,
      );
    })()
      .catch(reportError)
      .finally(() => {
        if (saveTask?.file === file) saveTask = undefined;
      });
    saveTask = { file, task };
    return task;
  }

  async function saveCopy(event: SubmitEvent) {
    event.preventDefault();
    const file = props.document();
    if (!file || copySubmitting) return;
    const form = event.currentTarget as HTMLFormElement;
    const name = new FormData(form).get("filename")?.toString().trim();
    const root = props.workspaceRoot;
    if (
      !root ||
      !name ||
      name
        .split(/[\\/]/)
        .some((part) => !part || part === ".." || part === ".") ||
      /[:\\]/.test(name)
    ) {
      setCopyError(
        root ? "Enter a name inside this folder" : "Open a folder first",
      );
      return;
    }
    const target = `${root.replace(/[/\\]+$/, "")}/${name}`;
    copySubmitting = true;
    try {
      if (writtenCopy !== target) {
        if (!(await file.saveAs(target))) return;
        writtenCopy = target;
      }
      if (file !== props.document()) return;
      if (props.visible) await props.onOpenFile?.(target);
      setSavingAs(false);
    } catch (error) {
      setCopyError(errorText(error));
    } finally {
      copySubmitting = false;
    }
  }

  return (
    <div class="relative flex h-full min-h-0 flex-col zoom-exempt">
      <Show when={isMarkdownPath(path())}>
        <MarkdownViewToggle
          mode="raw"
          renderedDisabled={cannotPreview()}
          renderedHint="Save to preview"
          onChange={(mode) => {
            if (mode === "rendered")
              void commands
                .workspaceCommand({
                  kind: "setMarkdownView",
                  tabId: props.tab.id,
                  rendered: true,
                })
                .catch(reportError);
          }}
        />
      </Show>
      <Show when={conflict()}>
        {(reason) => (
          <div
            role="status"
            class="flex flex-wrap items-center gap-2 border-b border-border px-3 py-1 text-xs"
          >
            <span class="mr-auto">
              {reason() === "changed"
                ? "This file changed on disk"
                : "This file can no longer be read from disk"}
            </span>
            <Button
              size="xs"
              variant="ghost"
              onClick={() => void props.document()?.load(true)}
            >
              {reason() === "changed" ? "Load the new version" : "Try again"}
            </Button>
            <Show when={dirty()}>
              <Button
                size="xs"
                variant="outline"
                onClick={() => void save(true)}
              >
                Save my version
              </Button>
            </Show>
          </div>
        )}
      </Show>
      <CodeEditor
        path={path()}
        size={props.text.size}
        content={props.text.content}
        preferences={preferences()}
        overrideLanguage={props.tab.overrideLanguage}
        extension={editorExtension()}
        onChange={(content) => props.document()?.change(content)}
        onClose={props.onClose}
        onSave={() => void save()}
        onLanguageChange={setLangId}
        onViewChange={viewChanged}
      />
      <Show when={savingAs()}>
        <Dialog title="Save as" onDismiss={() => setSavingAs(false)}>
          <form onSubmit={saveCopy} class="flex flex-col gap-3">
            <label for="save-copy-name" class="text-xs text-muted-foreground">
              Name{" "}
              <span class="break-all">
                in {props.workspaceRoot ?? "no folder"}
              </span>
            </label>
            <Input
              id="save-copy-name"
              name="filename"
              value={name()}
              onInput={() => setCopyError("")}
            />
            <span role="status" class="text-xs text-destructive">
              {copyError()}
            </span>
            <div class="flex justify-end gap-2">
              <Button
                variant="ghost"
                type="button"
                onClick={() => setSavingAs(false)}
              >
                Cancel
              </Button>
              <Button type="submit">Save</Button>
            </div>
          </form>
        </Dialog>
      </Show>
    </div>
  );
}
