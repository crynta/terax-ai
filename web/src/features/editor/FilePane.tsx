import { ShellDialog } from "@/app/ShellDialog";
import {
  commands,
  type Settings_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { commands as editorCommands } from "@/core/editorBindings";
import { useTopic } from "@/core/state";
import { CodeEditor, SYNTAX_MAX_BYTES } from "@/features/editor/CodeEditor";
import {
  createFileDocument,
  type DocumentConflict,
  type DocumentState,
  FORCE_READ_LIMIT,
} from "@/features/editor/document";
import { useEditorPreferences } from "@/features/editor/editorPreferences";
import { FileMedia } from "@/features/editor/FileMedia";
import {
  buildFormatterCommand,
  resolveFormatter,
} from "@/features/editor/formatterConfig";
import { createEditorLsp } from "@/features/lsp/editorLsp";
import type { PaneContentData } from "@/features/panes/PaneContent";
import type { PaneCapabilities } from "@/features/panes/paneRuntime";
import { Button } from "@/ui/button";
import { Input } from "@/ui/input";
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
  openSearchPanel,
  SearchQuery,
  setSearchQuery,
} from "@codemirror/search";
import { EditorView } from "@codemirror/view";
import { isMarkdownPath } from "@shared/lib/utils";
import { mediaPreviewKind } from "@shared/modules/editor/lib/mediaPreview";
import { parentDir } from "@shared/modules/explorer/lib/pathParent";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  createEffect,
  createMemo,
  createSignal,
  Match,
  onSettled,
  Show,
  Switch,
} from "solid-js";
import type {
  createInlineCompletion,
  InlineCompletionProvider,
} from "./inlineCompletion";

type EditorTab = PaneContentData<"editor">["tab"];
type FilePaneProps = PaneContentData<"editor"> & {
  completeInline?: InlineCompletionProvider;
  registerCapabilities(capabilities: PaneCapabilities["editor"]): () => void;
  workspace?: WorkspaceEnv;
  workspaceRoot?: string | null;
  onClose?(): void;
  onOpenFile?(
    path: string,
    line?: number,
    column?: number,
  ): void | Promise<void>;
};

function formatBytes(n: number) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

function watchDocument(
  path: string,
  workspace: WorkspaceEnv | null,
  onChange: () => void,
) {
  const current = getCurrentWebviewWindow();
  const dir = parentDir(path, workspace?.kind !== "wsl");
  const cleanPath = (value: string) => value.replace(/\\/g, "/");
  const key = cleanPath(path);
  let disposed = false;
  const handles: (() => void)[] = [];
  const retain = (pending: Promise<() => void>) =>
    pending.then((release) => {
      if (disposed) release();
      else handles.push(release);
    });
  const listeners = Promise.all([
    retain(
      current.listen<{ paths: string[] }>("fs:changed", ({ payload }) => {
        if (
          !disposed &&
          payload.paths.some((entry) => cleanPath(entry) === key)
        )
          onChange();
      }),
    ),
    retain(
      current.listen<{ path: string; source?: string }>(
        "fs:file-written",
        ({ payload }) => {
          if (!disposed && cleanPath(payload.path) === key) onChange();
        },
      ),
    ),
  ]);
  const watch = listeners
    .then(() => {
      if (disposed) return false;
      return commands.fsWatchAdd([dir], [path], workspace).then(() => true);
    })
    .catch(() => false);
  // Check once after the watcher baseline is taken so an edit made during
  // registration cannot be missed.
  void watch.then((registered) => {
    if (registered && !disposed) onChange();
  });
  return () => {
    disposed = true;
    for (const release of handles) release();
    void watch
      .then((registered) => {
        if (registered) return commands.fsWatchRemove([dir], [path], workspace);
      })
      .catch(() => {});
  };
}

export function FilePane(props: FilePaneProps) {
  const prefs = useTopic("settings") as { value?: Settings_Serialize };
  const preferences = useEditorPreferences();
  const [state, setState] = createSignal<DocumentState>({ kind: "loading" });
  const [conflict, setConflict] = createSignal<DocumentConflict | null>(null);
  const [dirty, setDirty] = createSignal(false);
  const [langId, setLangId] = createSignal<string | null>(null);
  const [savingAs, setSavingAs] = createSignal(false);
  const [copyError, setCopyError] = createSignal("");
  const [diagnostics, setDiagnostics] = createSignal({
    errors: 0,
    warnings: 0,
  });
  const path = createMemo(() => props.tab.path);
  const identity = createMemo(() => {
    const env = props.workspace;
    return JSON.stringify([
      props.tab.id,
      env?.kind ?? "local",
      env?.kind === "wsl" ? env.distro : null,
    ]);
  });
  let retained:
    | {
        identity: string;
        draft: NonNullable<ReturnType<NonNullable<typeof doc>["draft"]>>;
      }
    | undefined;
  const cannotPreview = () => dirty() || props.tab.dirty;
  const name = () => path().split(/[\\/]/).pop() ?? path();
  const text = createMemo(() => {
    const file = state();
    return file.kind === "text" ? file : undefined;
  });
  const media = createMemo(() => {
    const file = state();
    return file.kind === "binary" || file.kind === "toolarge"
      ? mediaPreviewKind(path())
      : null;
  });
  const lsp = createEditorLsp(() => ({
    path: path(),
    langId: langId(),
    ready: (text()?.size ?? Infinity) <= SYNTAX_MAX_BYTES,
    environment: props.workspace,
    settings: prefs.value,
    navigate: (target, line) => void props.onOpenFile?.(target, line),
  }));
  const [inline, setInline] =
    createSignal<ReturnType<typeof createInlineCompletion>>();
  createEffect(
    () =>
      props.visible &&
      prefs.value?.autocompleteEnabled &&
      (text()?.size ?? Infinity) <= SYNTAX_MAX_BYTES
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
              description: String(error),
            }),
          );
      return () => {
        current = false;
      };
    },
  );
  let view: EditorView | null = null;
  let pendingJump: { line: number; column?: number } | undefined;
  let copySubmitting = false;
  let writtenCopy: string | undefined;
  let doc: ReturnType<typeof createFileDocument> | undefined;
  let dirtyUpdates = Promise.resolve();
  let saveTask:
    | { file: NonNullable<typeof doc>; task: Promise<void> }
    | undefined;
  const reportError = (error: unknown) => {
    toast.error("Save failed", { description: String(error) });
  };

  function dirtyChange(dirty: boolean, id: EditorTab["id"]) {
    dirtyUpdates = dirtyUpdates
      .then(async () => {
        await commands.workspaceCommand({
          kind: "setEditorDirty",
          tabId: id,
          dirty,
        });
      })
      .catch(reportError);
  }

  createEffect(
    () => [path(), identity()] as const,
    ([source, documentIdentity]) => {
      const id = props.tab.id;
      const workspace = props.workspace ?? null;
      const draft =
        retained?.identity === documentIdentity ? retained.draft : undefined;
      retained = undefined;
      if (!draft) setState({ kind: "loading" });
      setDirty(!!draft);
      setConflict(null);
      setSavingAs(false);
      writtenCopy = undefined;
      const file = createFileDocument(
        {
          read: (force) =>
            editorCommands.fsReadEditorFile(source, workspace, force),
          write: (content, expected) =>
            editorCommands.fsSaveEditorFile(
              source,
              content,
              expected,
              workspace,
            ),
          saveCopy: async (target, content) => {
            await editorCommands.fsSaveFileAs(
              target,
              props.workspaceRoot ?? "",
              content,
              workspace,
            );
          },
        },
        {
          state: setState,
          conflict: setConflict,
          dirty: (next) => {
            setDirty(next);
            dirtyChange(next, id);
          },
          saved: lsp.saved,
          error: reportError,
          autoSaveDelay: () =>
            prefs.value?.editorAutoSave
              ? prefs.value.editorAutoSaveDelay
              : null,
        },
        draft,
      );
      doc = file;
      void file.load();
      const releaseWatch = watchDocument(
        source,
        workspace,
        () => void file.load(),
      );
      return () => {
        const draft = file.draft();
        if (draft) retained = { identity: documentIdentity, draft };
        doc = undefined;
        file.close();
        releaseWatch();
      };
    },
  );
  onSettled(() => {
    const releaseCapabilities = props.registerCapabilities({
      search: {
        kind: "editor",
        setQuery,
        clearQuery: () => setQuery(""),
        findNext(query) {
          setQuery(query);
          if (view) findNext(view);
        },
        findPrevious(query) {
          setQuery(query);
          if (view) findPrevious(view);
        },
        focus: () => view?.focus(),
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
        if (text() && props.onOpenFile) {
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
    });
    return releaseCapabilities;
  });

  function setQuery(query: string) {
    if (view)
      view.dispatch({
        effects: setSearchQuery.of(new SearchQuery({ search: query })),
      });
  }

  function jumpTo(line: number, column?: number) {
    if (!view) {
      pendingJump = { line, column };
      return;
    }
    const row = view.state.doc.line(
      Math.max(1, Math.min(line, view.state.doc.lines)),
    );
    const anchor =
      row.from + Math.max(0, Math.min((column ?? 1) - 1, row.length));
    view.dispatch({
      selection: { anchor },
      effects: EditorView.scrollIntoView(anchor, { y: "center" }),
    });
    view.focus();
  }

  createEffect(
    () => props.visible,
    (visible) => {
      if (visible) view?.focus();
      else setSavingAs(false);
    },
  );

  function viewChanged(next: EditorView | null) {
    view = next;
    if (!next) setDiagnostics({ errors: 0, warnings: 0 });
    if (next && props.visible && !pendingJump) next.focus();
    if (next && pendingJump) {
      const { line, column } = pendingJump;
      pendingJump = undefined;
      jumpTo(line, column);
    }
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
    const file = doc;
    if (!file) return Promise.resolve();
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
              description: "No language server formatter is available.",
            });
        } catch (error) {
          toast.error("Language server format failed", {
            description: String(error),
          });
        }
      }
      const environment = props.workspace ?? null;
      const source = path();
      if (doc !== file) return;
      await file.save(
        overwrite,
        formatter && formatter !== "lsp"
          ? async () => {
              const command = buildFormatterCommand(
                formatter,
                source,
                settings?.editorCustomFormatCommand ?? "",
              );
              try {
                if (!command)
                  throw new Error(
                    "No custom format command configured in Settings.",
                  );
                const result = await commands.shellRunCommand(
                  command,
                  parentDir(source, environment?.kind !== "wsl"),
                  20,
                  environment,
                );
                if (result.timed_out) throw new Error(`${formatter} timed out`);
                if (result.exit_code !== 0)
                  throw new Error(
                    result.stderr.trim().slice(-300) || `${formatter} failed`,
                  );
              } catch (error) {
                toast.error(`${formatter} format failed`, {
                  description: String(error),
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
    if (!doc || copySubmitting) return;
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
      setCopyError("Enter a file path relative to the workspace root.");
      return;
    }
    const target = `${root.replace(/[/\\]+$/, "")}/${name}`;
    copySubmitting = true;
    try {
      const file = doc;
      if (writtenCopy !== target) {
        if (!(await file.saveAs(target))) return;
        writtenCopy = target;
      }
      if (file !== doc) return;
      if (props.visible) await props.onOpenFile?.(target);
      setSavingAs(false);
    } catch (error) {
      setCopyError(String(error));
    } finally {
      copySubmitting = false;
    }
  }

  return (
    <Switch>
      <Match when={text()}>
        {(file) => (
          <div class="relative flex h-full min-h-0 flex-col zoom-exempt">
            <Show when={isMarkdownPath(path())}>
              <div class="absolute right-3 top-3 z-10 inline-flex items-center gap-0.5 rounded-md border border-border/60 bg-card p-0.5 text-[11px] shadow-sm">
                <button
                  type="button"
                  disabled={cannotPreview()}
                  title={cannotPreview() ? "Save to preview" : undefined}
                  class="rounded px-2 py-0.5 text-muted-foreground hover:text-foreground disabled:cursor-not-allowed disabled:opacity-40"
                  onClick={() => {
                    void commands
                      .workspaceCommand({
                        kind: "setMarkdownView",
                        tabId: props.tab.id,
                        rendered: true,
                      })
                      .catch(reportError);
                  }}
                >
                  Rendered
                </button>
                <button
                  type="button"
                  aria-pressed="true"
                  class="rounded bg-accent px-2 py-0.5 text-foreground"
                >
                  Raw
                </button>
              </div>
            </Show>
            <Show when={conflict()}>
              {(reason) => (
                <div
                  role="status"
                  class="flex flex-wrap items-center gap-2 border-b border-border px-3 py-1 text-xs"
                >
                  <span class="mr-auto">
                    {reason() === "changed"
                      ? "File changed on disk"
                      : "File is unavailable on disk"}
                  </span>
                  <Button
                    size="xs"
                    variant="ghost"
                    onClick={() => void doc?.load(true)}
                  >
                    Reload from disk
                  </Button>
                  <Show when={dirty()}>
                    <Button
                      size="xs"
                      variant="outline"
                      onClick={() => void save(true)}
                    >
                      Overwrite
                    </Button>
                  </Show>
                </div>
              )}
            </Show>
            <CodeEditor
              path={path()}
              size={file().size}
              content={file().content}
              preferences={preferences()}
              overrideLanguage={props.tab.overrideLanguage}
              extension={editorExtension()}
              onChange={(content) => doc?.change(content)}
              onClose={props.onClose}
              onSave={() => void save()}
              onLanguageChange={setLangId}
              onViewChange={viewChanged}
            />
            <Show when={savingAs()}>
              <ShellDialog title="Save as" onDismiss={() => setSavingAs(false)}>
                <form onSubmit={saveCopy} class="flex flex-col gap-3">
                  <label
                    for="save-copy-name"
                    class="text-xs text-muted-foreground"
                  >
                    Filename relative to the workspace root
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
              </ShellDialog>
            </Show>
          </div>
        )}
      </Match>
      <Match when={state().kind === "loading"}>
        <div class="flex h-full items-center justify-center text-xs text-muted-foreground">
          Loading…
        </div>
      </Match>
      <Match when={state().kind === "error"}>
        <div
          role="alert"
          class="flex h-full items-center justify-center px-6 text-center text-xs text-destructive"
        >
          {(state() as Extract<DocumentState, { kind: "error" }>).message}
        </div>
      </Match>
      <Match when={media()}>
        {(kind) => (
          <FileMedia
            kind={kind()}
            path={path()}
            workspace={props.workspace ?? null}
            active={props.visible}
          />
        )}
      </Match>
      <Match when={true}>
        {() => {
          const file = () =>
            state() as Extract<DocumentState, { kind: "binary" | "toolarge" }>;
          const canForce = () =>
            file().kind === "toolarge" && file().size <= FORCE_READ_LIMIT;
          return (
            <div class="flex h-full flex-col items-center justify-center gap-1 px-6 text-center">
              <div class="text-sm text-foreground">
                {file().kind === "binary" ? "Binary file" : "File too large"}
              </div>
              <div class="text-xs text-muted-foreground">
                {formatBytes(file().size)} ·{" "}
                {canForce()
                  ? "syntax features disabled"
                  : "preview not supported"}
              </div>
              <Show when={canForce()}>
                <button
                  type="button"
                  onClick={() => void doc?.load(false, true)}
                  class="mt-2 rounded-md border border-border bg-muted/60 px-3 py-1 text-xs text-foreground hover:bg-accent"
                >
                  Open anyway
                </button>
              </Show>
            </div>
          );
        }}
      </Match>
    </Switch>
  );
}
