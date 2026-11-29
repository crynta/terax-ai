import { commands, type WorkspaceView } from "@/core/commands";
import { useTopic } from "@/core/state";
import { onCleanup, Show } from "solid-js";

function SpaceSubscription(props: { id: string }) {
  useTopic(`space:${props.id}`);
  return null;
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
