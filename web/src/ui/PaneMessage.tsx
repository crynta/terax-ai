import { Button } from "@/ui/button";
import { EmptyState } from "@/ui/EmptyState";
import { Alert02Icon, File02Icon } from "@hugeicons/core-free-icons";
import { Spinner } from "@/ui/spinner";
import { Show } from "solid-js";

/** What a pane shows when it has no content of its own. */
export function PaneMessage(props: {
  title: string;
  detail?: string;
  failed?: boolean;
  action?: { label: string; run(): void };
}) {
  return (
    <div role={props.failed ? "alert" : undefined} class="flex h-full">
      <EmptyState
        icon={props.failed ? Alert02Icon : File02Icon}
        title={props.title}
        text={props.detail}
      >
        <Show when={props.action}>
          {(action) => (
            <Button
              type="button"
              size="xs"
              variant="secondary"
              onClick={() => action().run()}
            >
              {action().label}
            </Button>
          )}
        </Show>
      </EmptyState>
    </div>
  );
}

export const PaneLoading = () => (
  <div
    role="status"
    aria-label="Loading"
    class="flex h-full items-center justify-center text-muted-foreground"
  >
    <Spinner class="size-4" />
  </div>
);
