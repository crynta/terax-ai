import type { InlineCompletionProvider } from "./inlineCompletion";
import type { SpaceMeta_Serialize, WorkspaceEnv } from "@/core/commands";
import type { PaneContentRegistry } from "@/features/panes";
import { lazy, Loading, Show } from "solid-js";

const FilePane = lazy(() => import("./FilePane"), { export: "FilePane" });
const AiDiff = lazy(() => import("./DiffPane"), { export: "AiDiffPane" });

export function editorRegistry(options: {
  spaceFor(tabId: number): SpaceMeta_Serialize | undefined;
  close(tabId: number): void;
  open(path: string, line?: number, column?: number): Promise<void>;
  completeInline?: InlineCompletionProvider;
  nativeCompletion?: (
    ...args: [...Parameters<InlineCompletionProvider>, WorkspaceEnv | undefined]
  ) => ReturnType<InlineCompletionProvider>;
  review?: (approvalId: string, approved: boolean) => Promise<void>;
}): PaneContentRegistry {
  return {
    editor: (props) => {
      const native = options.nativeCompletion;
      const completeInline =
        options.completeInline ??
        (native &&
          ((request, signal) =>
            native(request, signal, options.spaceFor(props.tab.id)?.env)));
      return (
        <Loading>
          <FilePane
            {...props}
            workspace={options.spaceFor(props.tab.id)?.env}
            workspaceRoot={options.spaceFor(props.tab.id)?.root}
            onClose={() => options.close(props.tab.id)}
            onOpenFile={options.open}
            completeInline={completeInline}
          />
        </Loading>
      );
    },
    "ai-diff": (props) => (
      <Show when={props.visible}>
        <Loading>
          <AiDiff
            tab={props.tab}
            review={options.review}
            registerCapabilities={props.registerCapabilities}
          />
        </Loading>
      </Show>
    ),
  };
}
