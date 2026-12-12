import { toastEntries } from "@/ui/toast";
import type { JSX } from "@solidjs/web";
import { createMemo, lazy, Loading, Show } from "solid-js";

export { toast } from "@/ui/toast";

export type Position = `${"top" | "bottom"}-${"left" | "center" | "right"}`;

export interface ToasterProps {
  position?: Position;
  class?: string;
  duration?: number;
  style?: JSX.CSSProperties;
}

const ToastStack = lazy(() => import("./ToastStack"));

export function Toaster(props: ToasterProps) {
  const started = createMemo(
    (previous: boolean = false) => previous || toastEntries().length > 0,
  );

  return (
    <section
      aria-label="Notifications alt+T"
      aria-live="polite"
      aria-relevant="additions text"
      aria-atomic="false"
    >
      <Show when={started()}>
        <Loading>
          <ToastStack {...props} />
        </Loading>
      </Show>
    </section>
  );
}
