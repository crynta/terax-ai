import type { GitLogEntry, GraphRow } from "@/core/commands";
import { Icon } from "@/ui/Icon";
import { File02Icon } from "@hugeicons/core-free-icons";
import { cn } from "@shared/lib/utils";
import { GraphRail } from "./GraphRail";
import {
  authorInitials,
  authorTint,
  compactDate,
  highlight,
} from "./presentation";

type CommitRowProps = {
  commit: GitLogEntry;
  query: string;
  active: boolean;
  graphRow: GraphRow | null;
  railWidth: number;
  gridTemplate: string;
  onClick: (
    sha: string,
    event: MouseEvent & { currentTarget: HTMLButtonElement },
  ) => void;
};

export function CommitRow(props: CommitRowProps) {
  const commit = () => props.commit;
  const date = () => compactDate(commit().timestampSecs);
  const initials = () => authorInitials(commit().author);
  const totalStat = () => commit().insertions + commit().deletions;
  return (
    <button
      type="button"
      aria-haspopup="dialog"
      aria-expanded={props.active ? "true" : "false"}
      onClick={(event) => props.onClick(commit().sha, event)}
      class={cn(
        "group relative grid h-full w-full cursor-pointer items-center gap-3 border-l-2 border-transparent pr-3 text-left transition-colors",
        props.active
          ? "border-l-primary/70 bg-accent/45"
          : "hover:bg-accent/25",
      )}
      style={{ "grid-template-columns": props.gridTemplate }}
    >
      <div class="flex items-center justify-start pl-1">
        {props.graphRow ? (
          <GraphRail
            row={props.graphRow}
            rowHeight={32}
            width={props.railWidth}
            active={props.active}
          />
        ) : null}
      </div>
      <span class="pl-px font-mono text-[10.5px] tabular-nums text-muted-foreground/80">
        {commit().shortSha}
      </span>
      <span
        class={cn(
          "min-w-0 truncate text-[12px] leading-tight",
          props.active
            ? "font-semibold text-foreground"
            : "font-medium text-foreground/95",
        )}
      >
        {commit().subject ? (
          highlight(commit().subject, props.query)
        ) : (
          <span class="text-muted-foreground">(no subject)</span>
        )}
      </span>
      <span aria-hidden="true" />
      <span
        class="ml-2 inline-flex h-[18px] max-w-full min-w-0 items-center gap-1.5 justify-self-start self-center overflow-hidden rounded-md bg-foreground/6 pl-1 pr-1.5 text-[10.5px] font-medium text-foreground/85"
        title={commit().authorEmail || commit().author}
      >
        <span
          class="inline-flex size-3.5 shrink-0 items-center justify-center rounded-[3px] font-mono text-[8.5px] font-bold uppercase tabular-nums text-background"
          style={{
            "background-color": authorTint(
              commit().authorEmail || commit().author,
            ),
          }}
        >
          {initials()}
        </span>
        <span class="min-w-0 truncate">
          {commit().author
            ? highlight(commit().author, props.query)
            : "Unknown"}
        </span>
      </span>
      <span class="text-right font-mono text-[10.5px] tabular-nums text-muted-foreground/75">
        {date()}
      </span>
      <span class="flex min-w-0 items-center justify-end gap-1.5 font-mono text-[10px] tabular-nums">
        {commit().filesChanged > 0 ? (
          <span
            class="inline-flex items-center gap-1 text-muted-foreground/75"
            title={`${commit().filesChanged} ${commit().filesChanged === 1 ? "file" : "files"} changed`}
          >
            <Icon
              icon={File02Icon}
              size={10.5}
              strokeWidth={1.7}
              class="opacity-70"
            />
            <span class="font-medium">{commit().filesChanged}</span>
          </span>
        ) : null}
        {commit().filesChanged > 0 && totalStat() > 0 ? (
          <span
            aria-hidden="true"
            class="size-[3px] shrink-0 rounded-full bg-muted-foreground/30"
          />
        ) : null}
        {totalStat() > 0 ? (
          <span class="inline-flex items-center gap-1">
            {commit().insertions > 0 ? (
              <span class="font-semibold text-emerald-600/85 dark:text-emerald-400/85">
                +{commit().insertions}
              </span>
            ) : null}
            {commit().deletions > 0 ? (
              <span class="font-semibold text-rose-600/85 dark:text-rose-400/85">
                −{commit().deletions}
              </span>
            ) : null}
          </span>
        ) : commit().filesChanged === 0 ? (
          <span class="text-muted-foreground/40">—</span>
        ) : null}
      </span>
    </button>
  );
}
