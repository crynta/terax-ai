import type { InlineCompletionProvider } from "./inlineCompletion";
import type { SpaceMeta_Serialize } from "@/core/commands";
import type {
  PaneContentData,
  PaneContentRegistry,
} from "@/features/panes/PaneContent";
import { lazy, Loading, Show } from "solid-js";

const FilePane = lazy(() => import("./FilePane"), { export: "FilePane" });
const GitDiff = lazy(() => import("./DiffPane"), { export: "GitDiffPane" });
const AiDiff = lazy(() => import("./DiffPane"), { export: "AiDiffPane" });

export function editorRegistry(options: {
  spaceFor(tabId: number): SpaceMeta_Serialize | undefined;
  close(tabId: number): void;
  open(path: string, line?: number, column?: number): Promise<void>;
  completeInline?: InlineCompletionProvider;
  review?: (approvalId: string, approved: boolean) => Promise<void>;
}): PaneContentRegistry {
  const gitDiff = (props: PaneContentData<"git-diff" | "git-commit-file">) => (
    <Show when={props.visible}>
      <Loading>
        <GitDiff
          tab={props.tab}
          workspace={options.spaceFor(props.tab.id)?.env}
        />
      </Loading>
    </Show>
  );
  return {
    editor: (props) => (
      <Loading>
        <FilePane
          {...props}
          workspace={options.spaceFor(props.tab.id)?.env}
          workspaceRoot={options.spaceFor(props.tab.id)?.root}
          onClose={() => options.close(props.tab.id)}
          onOpenFile={options.open}
          completeInline={options.completeInline}
        />
      </Loading>
    ),
    "git-diff": gitDiff,
    "git-commit-file": gitDiff,
    "ai-diff": (props) => (
      <Show when={props.visible}>
        <Loading>
          <AiDiff tab={props.tab} review={options.review} />
        </Loading>
      </Show>
    ),
  };
}
