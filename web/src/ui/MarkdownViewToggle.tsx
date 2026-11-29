export type MarkdownView = "rendered" | "raw";

export function MarkdownViewToggle(props: {
  mode: MarkdownView;
  onChange: (mode: MarkdownView) => void;
  renderedDisabled?: boolean;
  renderedHint?: string;
}) {
  const inactive = "text-muted-foreground hover:text-foreground";
  const active = "bg-accent text-foreground";
  return (
    <div class="absolute right-3 top-3 z-10 inline-flex items-center gap-0.5 rounded-md border border-border/60 bg-card p-0.5 text-[11px] shadow-sm">
      <button
        type="button"
        onClick={() => props.onChange("rendered")}
        aria-pressed={props.mode === "rendered" ? "true" : "false"}
        disabled={props.renderedDisabled}
        title={props.renderedDisabled ? props.renderedHint : undefined}
        class={[
          "rounded px-2 py-0.5 transition-colors",
          props.mode === "rendered" ? active : inactive,
          props.renderedDisabled &&
            "cursor-not-allowed opacity-40 hover:text-muted-foreground",
        ]}
      >
        Rendered
      </button>
      <button
        type="button"
        onClick={() => props.onChange("raw")}
        aria-pressed={props.mode === "raw" ? "true" : "false"}
        class={[
          "rounded px-2 py-0.5 transition-colors",
          props.mode === "raw" ? active : inactive,
        ]}
      >
        Raw
      </button>
    </div>
  );
}
