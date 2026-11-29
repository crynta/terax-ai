import { createMemo, type Element, lazy, Show } from "solid-js";

export const FileExplorer = lazy(() =>
  import("@/features/explorer/FileExplorer").then((m) => ({
    default: m.FileExplorer,
  })),
);
export const SourceControlPanel = lazy(() =>
  import("@/features/source-control/SourceControlPanel").then((m) => ({
    default: m.SourceControlPanel,
  })),
);
export const GitHistoryPane = lazy(() =>
  import("@/features/git-history/GitHistoryPane").then((m) => ({
    default: m.GitHistoryPane,
  })),
);
export const GitDiffPane = lazy(() =>
  import("@/features/git-diff/GitDiffPane").then((m) => ({
    default: m.GitDiffPane,
  })),
);

export function AfterFirstShow(props: { visible: boolean; children: Element }) {
  const opened = createMemo(
    (seen: boolean | undefined): boolean => props.visible || !!seen,
  );
  return <Show when={opened()}>{props.children}</Show>;
}
