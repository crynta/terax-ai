import { loadFileExplorer } from "@/features/explorer";
import { createMemo, type Element, lazy, Show } from "solid-js";

export const FileExplorer = lazy(() =>
  loadFileExplorer().then((m) => ({
    default: m.FileExplorer,
  })),
);
const panels = () => import("@/app/panels");
export const SourceControlPanel = lazy(panels, {
  export: "SourceControlPanel",
});
export const AgentsView = lazy(panels, { export: "AgentsView" });
export const GitDiffPane = lazy(panels, { export: "GitDiffPane" });
export const GitHistoryPane = lazy(() =>
  import("@/features/git-history").then((m) => ({
    default: m.GitHistoryPane,
  })),
);

export function AfterFirstShow(props: { visible: boolean; children: Element }) {
  const opened = createMemo(
    (seen: boolean | undefined): boolean => props.visible || !!seen,
  );
  return <Show when={opened()}>{props.children}</Show>;
}
