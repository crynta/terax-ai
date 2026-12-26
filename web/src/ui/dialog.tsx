import type { JSX } from "@solidjs/web";
import { type Element, Loading, lazy } from "solid-js";

export type DialogProps = {
  title: string;
  onDismiss: () => void;
  children?: Element;
  description?: Element;
  class?: string;
  wide?: boolean;
  hideHeader?: boolean;
  /** A press beside it does not put it away. */
  keepOpenOutside?: boolean;
  showCloseButton?: boolean;
  initialFocus?: () => HTMLElement | undefined;
  returnFocus?: HTMLElement;
  onEscapeKeyDown?: (event: KeyboardEvent) => void;
  onKeyDown?: JSX.EventHandler<HTMLDivElement, KeyboardEvent>;
  shortcutScope?: string;
};

const DialogSurface = lazy(() => import("@/ui/dialog-surface"), {
  export: "DialogSurface",
});

function Modal(props: DialogProps & { alert?: boolean }) {
  const previous = props.returnFocus ?? document.activeElement;
  return (
    <Loading>
      <DialogSurface {...props} restoreFocus={previous} />
    </Loading>
  );
}

export function Dialog(props: DialogProps) {
  return <Modal {...props} />;
}

export function AlertDialog(props: DialogProps & { description: Element }) {
  return <Modal {...props} alert />;
}
