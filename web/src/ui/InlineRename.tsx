import { onSettled, untrack } from "solid-js";

export function InlineRename(props: {
  initial: string;
  label: string;
  class?: string;
  onCommit: (name: string) => void;
  onCancel: () => void;
}) {
  const initial = untrack(() => props.initial);
  let input!: HTMLInputElement;
  let finished = false;
  onSettled(() => {
    const frame = requestAnimationFrame(() => {
      input.focus();
      input.select();
    });
    return () => cancelAnimationFrame(frame);
  });

  function finish(commit: boolean) {
    if (finished) return;
    finished = true;
    if (commit) props.onCommit(input.value.trim());
    else props.onCancel();
  }

  return (
    <input
      ref={input}
      value={initial}
      aria-label={props.label}
      data-no-drag
      class={[
        "min-w-0 rounded-sm bg-background px-1 text-xs text-foreground outline-none ring-1 ring-border focus:ring-ring",
        props.class,
      ]}
      onKeyDown={(event) => {
        event.stopPropagation();
        if (event.isComposing || event.keyCode === 229) return;
        if (event.key !== "Enter" && event.key !== "Escape") return;
        event.preventDefault();
        finish(event.key === "Enter");
      }}
      onBlur={() => {
        if (document.hasFocus()) finish(input.value.trim() !== initial.trim());
      }}
    />
  );
}
