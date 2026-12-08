import { cn } from "@/lib/utils";
import { useAgentAttention } from "@/modules/agent-list";
import {
  FolderGitTwoIcon,
  FolderTreeIcon,
  RobotIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import type { SidebarViewId } from "./types";

const SIDEBAR_RAIL_HEIGHT = 36;

type RailItem = {
  id: SidebarViewId;
  label: string;
  icon: Parameters<typeof HugeiconsIcon>[0]["icon"];
  badge?: number;
  /** A status dot on the icon instead of a count. */
  dot?: "attention" | "done" | null;
};

type Props = {
  activeView: SidebarViewId;
  onSelectView: (view: SidebarViewId) => void;
  changedCount: number;
};

export function SidebarRail({ activeView, onSelectView, changedCount }: Props) {
  const agents = useAgentAttention();
  const items: RailItem[] = [
    { id: "explorer", label: "Files", icon: FolderTreeIcon },
    {
      id: "source-control",
      label: "Git",
      icon: FolderGitTwoIcon,
      badge: changedCount,
    },
    {
      id: "agents",
      label: "Agents",
      icon: RobotIcon,
      dot: agents.needsYou > 0 ? "attention" : agents.done > 0 ? "done" : null,
    },
  ];

  return (
    <div
      style={{ height: SIDEBAR_RAIL_HEIGHT }}
      className="flex shrink-0 items-stretch gap-1 border-t border-border/60 bg-foreground/[0.025] px-1.5 py-1"
    >
      {items.map((item) => {
        const isActive = item.id === activeView;
        const showBadge = !!item.badge && item.badge > 0;
        return (
          <button
            key={item.id}
            type="button"
            aria-label={
              item.dot === "attention"
                ? `${item.label}, an agent needs you`
                : item.dot === "done"
                  ? `${item.label}, an agent finished`
                  : item.label
            }
            aria-pressed={isActive}
            onClick={() => onSelectView(item.id)}
            className={cn(
              "group relative flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-md text-[11px] font-medium outline-none transition-colors duration-[var(--dur-base)]",
              "focus-visible:ring-2 focus-visible:ring-primary/40",
              isActive
                ? "bg-foreground/[0.07] text-foreground dark:bg-foreground/[0.09]"
                : "text-muted-foreground hover:bg-foreground/[0.045] hover:text-foreground",
            )}
          >
            <span className="relative flex shrink-0">
              <HugeiconsIcon
                icon={item.icon}
                size={14}
                strokeWidth={isActive ? 2 : 1.75}
                className="transition-[stroke-width] duration-[var(--dur-base)]"
              />
              {item.dot ? (
                <span
                  className={cn(
                    "absolute -right-1 -top-0.5 size-1.5 rounded-full",
                    item.dot === "attention" ? "bg-amber-500" : "bg-sky-500",
                  )}
                />
              ) : null}
            </span>
            <span>{item.label}</span>
            {showBadge ? (
              <span className="inline-flex h-4 min-w-4 items-center justify-center rounded-full border border-border/60 bg-card px-1 text-[9px] font-semibold leading-none tabular-nums text-muted-foreground/95">
                {item.badge! > 99 ? "99+" : item.badge}
              </span>
            ) : null}
          </button>
        );
      })}
    </div>
  );
}
