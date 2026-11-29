import {
  commands,
  type SpaceView_Serialize,
  type WorkspaceView,
} from "@/core/commands";
import { useTopic } from "@/core/state";
import { onCleanup, Show } from "solid-js";

function DiffSubscription(props: { tabId: number }) {
  useTopic(`workspace-diff:${props.tabId}`);
  return null;
}

function SpaceSubscription(props: { id: string }) {
  const space = useTopic(`space:${props.id}`) as {
    readonly value?: SpaceView_Serialize;
  };
  const activeDiff = () => {
    const view = space.value;
    return view?.tabs.find(
      (tab) => tab.id === view.activeTabId && tab.kind === "ai-diff",
    )?.id;
  };
  return (
    <Show when={activeDiff()} keyed>
      {(tabId: number) => <DiffSubscription tabId={tabId} />}
    </Show>
  );
}

export function WorkspaceSubscriptions() {
  const workspace = useTopic("workspace") as { readonly value?: WorkspaceView };
  const flush = () => {
    void commands
      .workspaceFlush()
      .catch((error: unknown) =>
        console.error("Could not save workspace", error),
      );
  };
  const onVisibility = () => {
    if (document.visibilityState === "hidden") flush();
  };
  window.addEventListener("blur", flush);
  document.addEventListener("visibilitychange", onVisibility);
  onCleanup(() => {
    window.removeEventListener("blur", flush);
    document.removeEventListener("visibilitychange", onVisibility);
  });
  return (
    <Show when={workspace.value?.activeId} keyed>
      {(id: string) => <SpaceSubscription id={id} />}
    </Show>
  );
}
