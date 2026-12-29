import { Icon } from "@/ui/Icon";
import { GitCompareIcon } from "@hugeicons/core-free-icons";
import { Show } from "solid-js";

export type ReviewButtonProps = {
  open: boolean;
  /** Lines since the last commit. */
  added?: number;
  removed?: number;
  shortcut: string;
  onToggle(): void;
};

const short = (lines: number) =>
  lines < 10_000 ? lines.toLocaleString("en") : `${Math.round(lines / 1_000)}k`;

/** Opens the review, and says from anywhere how much has changed. */
export function ReviewButton(props: ReviewButtonProps) {
  const lines = () => (props.added ?? 0) + (props.removed ?? 0);
  return (
    <button
      type="button"
      class={[
        "flex h-6 shrink-0 items-center gap-1.5 rounded-md px-2 text-xs tabular-nums outline-none transition-colors hover:bg-foreground/[0.06] hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50",
        props.open
          ? "bg-foreground/[0.08] text-foreground"
          : "text-muted-foreground",
      ]}
      aria-label={
        lines()
          ? `Review, ${props.added} lines added, ${props.removed} removed`
          : "Review"
      }
      aria-pressed={props.open ? "true" : "false"}
      title={`Review (${props.shortcut})`}
      onClick={() => props.onToggle()}
    >
      <Icon icon={GitCompareIcon} size={13} strokeWidth={1.75} />
      <span>Review</span>
      <Show when={lines()}>
        <span class="text-emerald-600 dark:text-emerald-400">
          +{short(props.added ?? 0)}
        </span>
        <span class="text-rose-600 dark:text-rose-400">
          −{short(props.removed ?? 0)}
        </span>
      </Show>
    </button>
  );
}
