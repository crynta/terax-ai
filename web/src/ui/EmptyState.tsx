import { type Element, Show } from "solid-js";
import { Icon } from "@/ui/Icon";

/** What a place shows while it has nothing to list. */
export function EmptyState(props: {
  icon: Parameters<typeof Icon>[0]["icon"];
  title: string;
  text?: string;
  children?: Element;
}) {
  return (
    <div class="flex flex-1 flex-col items-center justify-center gap-1 px-6 py-8 text-center">
      <span class="mb-2 grid size-10 place-items-center rounded-xl border border-border/60 bg-gradient-to-b from-foreground/[0.07] to-foreground/[0.02] text-muted-foreground shadow-xs">
        <Icon icon={props.icon} size={18} strokeWidth={1.5} />
      </span>
      <p class="text-[13px] font-medium text-foreground">{props.title}</p>
      <Show when={props.text}>
        <p class="max-w-72 text-xs leading-relaxed text-balance text-muted-foreground [overflow-wrap:anywhere]">
          {props.text}
        </p>
      </Show>
      <Show when={props.children}>
        <div class="mt-2.5">{props.children}</div>
      </Show>
    </div>
  );
}
