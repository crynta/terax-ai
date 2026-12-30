import type { WorkspaceEnv } from "@/core/commands";
import type { PaneCapabilities, PaneContentData } from "@/features/panes";
import type { InlineCompletionProvider } from "./inlineCompletion";

export type PendingJump = { line: number; column?: number; focus: boolean };

export type TextPaneRuntime = {
  autoSaveDelay(): number | null;
  saved(snapshot: string): void;
  capabilities: PaneCapabilities["editor"];
};

export type FilePaneProps = PaneContentData<"editor"> & {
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
