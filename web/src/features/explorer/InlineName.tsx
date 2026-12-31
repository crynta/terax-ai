import { onSettled, untrack } from "solid-js";

export function InlineName(props: {
  initial: string;
  placeholder?: string;
  directory?: boolean;
  onCommit(name: string, restoreFocus: boolean): void;
  onCancel(restoreFocus: boolean): void;
}) {
  let input!: HTMLInputElement;
  let finished = false;
  const initial = untrack(() => props.initial);
  const directory = untrack(() => props.directory);
  onSettled(() => {
    input.focus({ preventScroll: true });
    const dot = directory ? -1 : initial.lastIndexOf(".");
    input.setSelectionRange(0, dot > 0 ? dot : initial.length);
  });

  function finish(commit: boolean, restoreFocus: boolean) {
    if (finished) return;
    finished = true;
    const name = input.value.trim();
    if (commit && name && name !== initial) props.onCommit(name, restoreFocus);
    else props.onCancel(restoreFocus);
  }

  return (
    <input
      ref={input}
      value={initial}
      placeholder={props.placeholder}
      aria-label={props.placeholder ?? "Rename"}
      onKeyDown={(event) => {
        event.stopPropagation();
        if (event.isComposing || event.keyCode === 229) return;
        if (event.key !== "Enter" && event.key !== "Escape") return;
        event.preventDefault();
        finish(event.key === "Enter", true);
      }}
      onBlur={() => finish(true, false)}
      class="-ml-1.5 h-5.5 min-w-0 flex-1 truncate rounded-sm border border-border bg-background px-[5px] text-[13px] text-foreground outline-none placeholder:text-muted-foreground focus:border-ring"
    />
  );
}
