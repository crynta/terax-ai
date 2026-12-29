import { commands, type ReadResult, type WorkspaceEnv } from "@/core/commands";
import { errorText } from "@/core/errorText";
import { watchPreviewFile } from "@/core/watchPreviewFile";
import { createCoalescer } from "@/core/fileReload";
import {
  type Accessor,
  createEffect,
  createMemo,
  createSignal,
  untrack,
} from "solid-js";

export type MarkdownStatus =
  | { kind: "loading" }
  | { kind: "ready"; content: string }
  | { kind: "binary" }
  | { kind: "toolarge"; size: number; limit: number }
  | { kind: "error"; message: string };

const LOADING: MarkdownStatus = { kind: "loading" };

function toStatus(result: ReadResult): MarkdownStatus {
  if (result.kind === "text") return { kind: "ready", content: result.content };
  if (result.kind === "binary") return { kind: "binary" };
  return { kind: "toolarge", size: result.size, limit: result.limit };
}

export function createMarkdownDocument(
  path: Accessor<string>,
  visible: Accessor<boolean>,
  workspace: Accessor<WorkspaceEnv | null>,
): Accessor<MarkdownStatus> {
  const source = createMemo(() => ({ path: path(), workspace: workspace() }));
  const [snapshot, setSnapshot] = createSignal<{
    source: ReturnType<typeof source>;
    status: MarkdownStatus;
  }>();
  let refreshIfStale: (() => void) | undefined;

  createEffect(source, (current) => {
    const { path, workspace } = current;
    let disposed = false;
    let stale = false;
    let reads = 0;
    let status = LOADING;

    const publish = (next: MarkdownStatus) => {
      if (
        status.kind === "ready" &&
        next.kind === "ready" &&
        status.content === next.content
      )
        return;
      status = next;
      setSnapshot({ source: current, status });
    };
    const read = () => {
      const id = ++reads;
      void commands.fsReadFile(path, workspace, null).then(
        (result) => {
          if (!disposed && id === reads) publish(toStatus(result));
        },
        (error: unknown) => {
          if (!disposed && id === reads && status.kind === "loading") {
            publish({ kind: "error", message: errorText(error) });
          }
        },
      );
    };
    const changes = createCoalescer(() => {
      if (untrack(visible)) read();
      else stale = true;
    });
    const onTouched = () => {
      if (untrack(visible)) changes.poke();
      else stale = true;
    };
    refreshIfStale = () => {
      if (!stale) return;
      stale = false;
      changes.cancel();
      read();
    };

    setSnapshot(undefined);
    const stop = watchPreviewFile(path, workspace, read, onTouched);
    return () => {
      disposed = true;
      changes.cancel();
      refreshIfStale = undefined;
      stop();
    };
  });

  createEffect(visible, (shown) => {
    if (shown) refreshIfStale?.();
  });

  return () => {
    const result = snapshot();
    return result?.source === source() ? result.status : LOADING;
  };
}
