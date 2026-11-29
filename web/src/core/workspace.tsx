import type {
  SpaceView_Serialize,
  WorkspaceView_Serialize,
} from "@/core/commands";
import { useTopic } from "@/core/state";
import { createEffect, createMemo } from "solid-js";

export function workspaceTopics(native: boolean) {
  const workspace: { value?: WorkspaceView_Serialize } = native
    ? (useTopic("workspace") as { value?: WorkspaceView_Serialize })
    : {};
  const activeId = createMemo(() => workspace.value?.activeId);
  const space = createMemo(() => {
    const id = activeId();
    return id
      ? (useTopic(`space:${id}`) as { value?: SpaceView_Serialize })
      : undefined;
  });
  const activeDiff = createMemo(() => {
    const view = space()?.value;
    const tab = view?.tabs.find((tab) => tab.id === view.activeTabId);
    return tab?.kind === "ai-diff" ? tab.id : undefined;
  });
  createEffect(
    () => {
      const id = activeDiff();
      if (id !== undefined) useTopic(`workspace-diff:${id}`);
    },
    () => {},
  );
  return { workspace: () => workspace.value, space: () => space()?.value };
}
