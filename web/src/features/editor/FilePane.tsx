import { commands } from "@/core/commands";
import { commands as editorCommands } from "@/core/editorBindings";
import { watchPreviewFile } from "@/core/watchPreviewFile";
import {
  createFileDocument,
  type DocumentConflict,
  type DocumentState,
  FORCE_READ_LIMIT,
} from "@/features/editor/document";
import { FileMedia } from "@/features/editor/FileMedia";
import { mediaPreviewKind } from "@/features/editor/lib/mediaPreview";
import type { PaneContentData } from "@/features/panes";
import { toast } from "@/ui/toast";
import {
  createEffect,
  createMemo,
  createSignal,
  Loading,
  lazy,
  Match,
  Show,
  Switch,
} from "solid-js";
import type {
  FilePaneProps,
  PendingJump,
  TextPaneRuntime,
} from "./filePaneTypes";

type EditorTab = PaneContentData<"editor">["tab"];

const TextFilePane = lazy(() => import("./TextFilePane"), {
  export: "TextFilePane",
});

function formatBytes(n: number) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

function LoadingFile() {
  return (
    <div class="flex h-full items-center justify-center text-xs text-muted-foreground">
      Loading…
    </div>
  );
}

export function FilePane(props: FilePaneProps) {
  const [state, setState] = createSignal<DocumentState>({ kind: "loading" });
  const [conflict, setConflict] = createSignal<DocumentConflict | null>(null);
  const [dirty, setDirty] = createSignal(false);
  const [textRuntime, setTextRuntime] = createSignal<TextPaneRuntime>();
  const path = createMemo(() => props.tab.path);
  const identity = createMemo(
    () => {
      const workspace = props.workspace ?? null;
      return {
        id: props.tab.id,
        workspace,
        distro: workspace?.kind === "wsl" ? workspace.distro : null,
      };
    },
    { equals: (a, b) => a.id === b.id && a.distro === b.distro },
  );
  let retained:
    | {
        identity: ReturnType<typeof identity>;
        draft: NonNullable<ReturnType<NonNullable<typeof doc>["draft"]>>;
      }
    | undefined;
  const text = createMemo(() => {
    const file = state();
    return file.kind === "text" ? file : undefined;
  });
  const media = createMemo(() => {
    const file = state();
    const assetPath = path();
    const kind =
      file.kind === "binary" || file.kind === "toolarge"
        ? mediaPreviewKind(assetPath)
        : null;
    // A fresh disk snapshot needs a fresh URL even if the type and path match.
    return kind ? { kind, path: assetPath } : null;
  });
  let pendingJump: PendingJump | undefined;
  let doc: ReturnType<typeof createFileDocument> | undefined;
  let dirtyUpdates = Promise.resolve();

  function takePendingJump() {
    const jump = pendingJump;
    pendingJump = undefined;
    return jump;
  }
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
      const { id, workspace } = documentIdentity;
      const draft =
        retained?.identity === documentIdentity ? retained.draft : undefined;
      retained = undefined;
      if (!draft) setState({ kind: "loading" });
      setDirty(!!draft);
      setConflict(null);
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
          saved: () => textRuntime()?.saved(),
          error: reportError,
          autoSaveDelay: () => textRuntime()?.autoSaveDelay() ?? null,
        },
        draft,
      );
      doc = file;
      const load = () => void file.load();
      const releaseWatch = watchPreviewFile(source, workspace, load, load);
      return () => {
        const draft = file.draft();
        if (draft) retained = { identity: documentIdentity, draft };
        doc = undefined;
        file.close();
        releaseWatch();
      };
    },
  );
  function deferJump(line: number, column?: number, focus = true) {
    pendingJump = { line, column, focus };
  }

  createEffect(textRuntime, (runtime) =>
    props.registerCapabilities(runtime?.capabilities ?? { jumpTo: deferJump }),
  );

  return (
    <Switch>
      <Match when={text()}>
        {(file) => (
          <Loading fallback={<LoadingFile />}>
            <TextFilePane
              {...props}
              text={file()}
              dirty={dirty()}
              conflict={conflict()}
              document={() => doc}
              takePendingJump={takePendingJump}
              deferJump={deferJump}
              bindTextRuntime={(runtime) => {
                setTextRuntime(runtime);
                return () =>
                  setTextRuntime((current) =>
                    current === runtime ? undefined : current,
                  );
              }}
              reportError={reportError}
            />
          </Loading>
        )}
      </Match>
      <Match when={state().kind === "loading"}>
        <LoadingFile />
      </Match>
      <Match when={state().kind === "error"}>
        <div
          role="alert"
          class="flex h-full items-center justify-center px-6 text-center text-xs text-destructive"
        >
          {(state() as Extract<DocumentState, { kind: "error" }>).message}
        </div>
      </Match>
      <Match when={media()} keyed>
        {(asset) => (
          <FileMedia
            kind={asset.kind}
            path={asset.path}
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
