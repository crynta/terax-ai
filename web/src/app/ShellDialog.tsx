import { type Element, onSettled } from "solid-js";

export function ShellDialog(props: {
  title: string;
  onDismiss: () => void;
  children?: Element;
  wide?: boolean;
}) {
  let dialog!: HTMLDialogElement;
  onSettled(() => {
    const previous = document.activeElement;
    dialog.showModal();
    return () => {
      dialog.close();
      if (previous instanceof HTMLElement && previous.isConnected)
        previous.focus();
    };
  });
  return (
    <dialog
      ref={dialog}
      aria-label={props.title}
      onCancel={(event) => {
        event.preventDefault();
        props.onDismiss();
      }}
      onPointerDown={(event) => {
        if (event.target === dialog) props.onDismiss();
      }}
      class={[
        "m-auto w-full rounded-2xl bg-popover p-0 text-popover-foreground shadow-2xl ring-1 ring-foreground/10 backdrop:bg-black/50",
        props.wide ? "max-w-[440px]" : "max-w-sm",
      ]}
    >
      <div class="flex flex-col gap-4 p-5">
        <h2 class="text-sm font-semibold">{props.title}</h2>
        {props.children}
      </div>
    </dialog>
  );
}
