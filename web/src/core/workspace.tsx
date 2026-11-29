import type { SpaceView_Serialize, WorkspaceView_Serialize } from "@/core/commands";
import { useTopic } from "@/core/state";
import { createMemo } from "solid-js";

export function workspaceTopics(native: boolean) {
  const workspace: { value?: WorkspaceView_Serialize } = native ? useTopic("workspace") as { value?: WorkspaceView_Serialize } : {};
  const activeId = createMemo(() => workspace.value?.activeId);
  const space = createMemo(() => {
    const id = activeId();
    return id ? useTopic(`space:${id}`) as { value?: SpaceView_Serialize } : undefined;
  });
  return { workspace: () => workspace.value, space: () => space()?.value };
}
