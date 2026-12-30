import { commands } from "@/core/commands";
import { commands as editorCommands } from "@/core/editorBindings";
import { errorText } from "@/core/errorText";
import { formatBytes } from "@/core/formatBytes";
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
import { PaneMessage } from "@/ui/PaneMessage";
import { Spinner } from "@/ui/spinner";
import { toast } from "@/ui/toast";
import {
  createEffect,
  createMemo,
  createSignal,
  Loading,
  lazy,
  Match,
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

function LoadingFile() {
  return (
    <div
      role="status"
      aria-label="Opening the file"
      class="flex h-full items-center justify-center text-muted-foreground"
    >
      <Spinner class="size-4" />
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
    if (file.kind !== "binary" && file.kind !== "toolarge") return null;
    const assetPath = path();
    const kind = mediaPreviewKind(assetPath);
    // A fresh disk snapshot needs a fresh URL even if the type and path match.
    return kind ? { kind, path: assetPath, pdfVersion: file.pdfVersion } : null;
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
    toast.error("Save failed", { description: errorText(error) });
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
            editorCommands.fsReadEditorFile(source, workspace, force, dirty()),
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
        <PaneMessage
          failed
          title="Could not open this file"
          detail={
            (state() as Extract<DocumentState, { kind: "error" }>).message
          }
          action={{ label: "Retry", run: () => void doc?.load() }}
        />
      </Match>
      <Match when={media()} keyed>
        {(asset) => (
          <FileMedia
            kind={asset.kind}
            path={asset.path}
            pdfVersion={asset.pdfVersion}
            retry={asset.pdfVersion ? () => void doc?.load() : undefined}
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
            <PaneMessage
              title={
                file().kind === "binary"
                  ? "This file has no text to show"
                  : "This file is very large"
              }
              detail={
                canForce()
                  ? `${formatBytes(file().size)}. It opens without colors and completion.`
                  : formatBytes(file().size)
              }
              action={
                canForce()
                  ? {
                      label: "Open anyway",
                      run: () => void doc?.load(false, true),
                    }
                  : undefined
              }
            />
          );
        }}
      </Match>
    </Switch>
  );
}
