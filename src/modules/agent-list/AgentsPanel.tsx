import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { Spinner } from "@/components/ui/spinner";
import { cn } from "@/lib/utils";
import { displayAgent, useAgentStore } from "@/modules/agents";
import { AgentIcon } from "@/modules/agents/lib/agentIcon";
import { useSpaces } from "@/modules/spaces";
import type { Tab } from "@/modules/tabs";
import { leafIdForPty, usePeekStore } from "@/modules/terminal";
import { useSubagentRail } from "@/modules/terminal/lib/subagentRail";
import { ArrowDown01Icon, ArrowRight01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { type ReactNode, useEffect, useMemo, useState } from "react";
import {
  type AgentGroup,
  type AgentRow,
  type AgentRowState,
  type AgentSort,
  buildAgentRows,
  groupAgentRows,
  type ListTab,
  type RowSubagent,
  PINNED_GROUP_ID,
  shortAge,
  STATE_LABEL,
} from "./lib/agentList";
import { acknowledgeLeaves } from "./AgentStateBridge";
import { useAgentMarks } from "./marksStore";
import { readAgentSort, toListTabs, writeAgentSort } from "./navigation";
import { agentsByLeaf, useAgentRegistry } from "./registryStore";

const AGE_TICK_MS = 30_000;

function useNow(running: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!running) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), AGE_TICK_MS);
    return () => window.clearInterval(timer);
  }, [running]);
  return now;
}

function StateMark({ state }: { state: AgentRowState }) {
  if (state === "working") {
    return <Spinner aria-label="Working" className="size-3 text-emerald-500" />;
  }
  return (
    <span
      role="img"
      aria-label={STATE_LABEL[state]}
      className={cn(
        "block size-2 rounded-full",
        state === "needs-you" && "bg-amber-500",
        state === "done" && "bg-sky-500",
        state === "idle" && "border border-muted-foreground/50",
      )}
    />
  );
}

type Props = {
  tabs: Tab[];
  activeId: number;
  visible: boolean;
  onActivate: (tabId: number, leafId: number) => void;
  onActivateLocal: () => void;
};

export default function AgentsPanel({
  tabs,
  activeId,
  visible,
  onActivate,
  onActivateLocal,
}: Props) {
  const local = useAgentStore((s) => s.localAgent);
  const registry = useAgentRegistry((s) => s.registry);
  const pinned = useAgentMarks((s) => s.pinned);
  const unread = useAgentMarks((s) => s.unread);
  const spaces = useSpaces((s) => s.spaces);
  const [sort, setSort] = useState<AgentSort>(readAgentSort);
  const listTabs = useMemo<ListTab[]>(() => toListTabs(tabs), [tabs]);

  const rows = useMemo(
    () =>
      buildAgentRows({
        agents: agentsByLeaf(registry, leafIdForPty),
        tabs: listTabs,
        spaces,
        activeTabId: activeId,
        local,
        marks: { pinned, unread },
      }),
    [registry, listTabs, spaces, activeId, local, pinned, unread],
  );
  const now = useNow(visible && rows.length > 0);

  const toggleSort = () => {
    const next: AgentSort = sort === "priority" ? "space" : "priority";
    setSort(next);
    writeAgentSort(next);
  };

  return (
    <AgentsView
      key={sort}
      rows={rows}
      sort={sort}
      now={now}
      onToggleSort={toggleSort}
      onActivate={(row) =>
        row.target
          ? onActivate(row.target.tabId, row.target.leafId)
          : onActivateLocal()
      }
      actions={ROW_ACTIONS}
      peekable={canPeekOver(tabs, activeId)}
    />
  );
}

/** A peek draws in the terminal layer, so only a terminal tab can be peeked over. */
function canPeekOver(tabs: readonly Tab[], activeId: number): boolean {
  return tabs.find((tab) => tab.id === activeId)?.kind === "terminal";
}

/** What a row with a pane offers besides going to it. */
export type RowActions = {
  peek: (leafId: number) => void;
  togglePin: (leafId: number) => void;
  markUnread: (leafId: number) => void;
  markRead: (leafId: number) => void;
  /** Opens the sub-agent rail beside the pane, optionally on one sub-agent. */
  showSubagents: (leafId: number, subId?: string) => void;
};

const ROW_ACTIONS: RowActions = {
  peek: (leafId) => usePeekStore.getState().open(leafId),
  togglePin: (leafId) => useAgentMarks.getState().togglePin(leafId),
  markUnread: (leafId) => useAgentMarks.getState().markUnread(leafId),
  markRead: (leafId) => {
    useAgentMarks.getState().clearUnread([leafId]);
    acknowledgeLeaves([leafId]);
  },
  showSubagents: (leafId, subId) =>
    useSubagentRail.getState().show(leafId, subId),
};

export function AgentsView({
  rows,
  sort,
  now,
  onToggleSort,
  onActivate,
  actions,
  peekable = true,
}: {
  rows: AgentRow[];
  sort: AgentSort;
  now: number;
  onToggleSort: () => void;
  onActivate: (row: AgentRow) => void;
  actions?: RowActions;
  /** A peek shows over a terminal tab only; elsewhere the rows offer Go to. */
  peekable?: boolean;
}) {
  const [folded, setFolded] = useState<ReadonlySet<string>>(() => new Set());
  const groups = useMemo(() => groupAgentRows(rows, sort), [rows, sort]);
  const showSpace =
    sort === "priority" && new Set(rows.map((row) => row.spaceId)).size > 1;

  const toggleFold = (id: string) =>
    setFolded((prev) => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      return next;
    });

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex h-9 shrink-0 items-center gap-2 pl-3 pr-1.5">
        <span className="text-[10.5px] font-semibold uppercase tracking-[0.12em] text-muted-foreground/85">
          Agents
        </span>
        {rows.length > 0 ? (
          <span className="text-[11px] tabular-nums text-muted-foreground/60">
            {rows.length}
          </span>
        ) : null}
        <button
          type="button"
          onClick={onToggleSort}
          title="Switch between status and space grouping"
          className="ml-auto h-6 cursor-pointer rounded-md px-1.5 text-[11px] text-muted-foreground outline-none transition-colors hover:bg-foreground/[0.06] hover:text-foreground focus-visible:ring-2 focus-visible:ring-primary/40"
        >
          {sort === "priority" ? "By status" : "By space"}
        </button>
      </div>
      {rows.length === 0 ? (
        <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-1 px-5 pb-8 text-center">
          <div className="text-[12px] font-medium text-foreground/80">
            No agents running
          </div>
          <div className="text-[11px] leading-snug text-muted-foreground">
            Start Claude Code, Codex or another agent in a terminal and it shows
            up here with its status.
          </div>
        </div>
      ) : (
        <div className="min-h-0 flex-1 overflow-y-auto px-1.5 pb-2">
          {groups.map((group) => (
            <Group
              key={group.id}
              group={group}
              folded={folded.has(group.id)}
              onToggle={() => toggleFold(group.id)}
              now={now}
              showSpace={showSpace}
              onActivate={onActivate}
              actions={actions}
              peekable={peekable}
              foldedRows={folded}
              onToggleRow={toggleFold}
            />
          ))}
        </div>
      )}
    </div>
  );
}

function Group({
  group,
  folded,
  onToggle,
  now,
  showSpace,
  onActivate,
  actions,
  peekable,
  foldedRows,
  onToggleRow,
}: {
  group: AgentGroup;
  folded: boolean;
  onToggle: () => void;
  now: number;
  showSpace: boolean;
  onActivate: (row: AgentRow) => void;
  actions?: RowActions;
  peekable: boolean;
  foldedRows: ReadonlySet<string>;
  onToggleRow: (key: string) => void;
}) {
  return (
    <section className="pt-1">
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={!folded}
        className="flex h-6 w-full cursor-pointer items-center gap-1 rounded-md px-1.5 text-[11px] font-medium text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:ring-2 focus-visible:ring-primary/40"
      >
        <HugeiconsIcon
          icon={folded ? ArrowRight01Icon : ArrowDown01Icon}
          size={12}
          strokeWidth={2}
          className="shrink-0"
        />
        <span className="truncate">{group.label}</span>
        <span className="tabular-nums text-muted-foreground/60">
          {group.rows.length}
        </span>
        {folded ? (
          <span className="ml-auto flex size-4 items-center justify-center">
            <StateMark state={group.state} />
          </span>
        ) : null}
      </button>
      {folded
        ? null
        : group.rows.map((row) => {
            const subsFolded = foldedRows.has(row.key);
            return (
              <div key={row.key}>
                <Row
                  row={row}
                  now={now}
                  showSpace={showSpace || group.id === PINNED_GROUP_ID}
                  onClick={() => onActivate(row)}
                  actions={actions}
                  peekable={peekable}
                  subsFolded={subsFolded}
                  onToggleSubs={() => onToggleRow(row.key)}
                />
                {subsFolded
                  ? null
                  : row.subagents.map((sub, index) => (
                      <SubagentRow
                        key={sub.id}
                        sub={sub}
                        last={index === row.subagents.length - 1}
                        now={now}
                        onClick={() => {
                          onActivate(row);
                          if (row.target)
                            actions?.showSubagents(row.target.leafId, sub.id);
                        }}
                      />
                    ))}
              </div>
            );
          })}
    </section>
  );
}

function SubagentRow({
  sub,
  last,
  now,
  onClick,
}: {
  sub: RowSubagent;
  last: boolean;
  now: number;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      title={`${sub.type}: open the sub-agents beside its agent`}
      className="flex h-[26px] w-full cursor-pointer items-center rounded-md pr-2 pl-[15px] text-left text-[12px] outline-none transition-colors hover:bg-foreground/[0.045] focus-visible:ring-2 focus-visible:ring-primary/40"
    >
      {/* The tree line: a rounded elbow into this row, continuing below unless it is the last. */}
      <span
        aria-hidden="true"
        className="relative mr-1.5 h-full w-2.5 shrink-0"
      >
        <span className="absolute top-0 left-0 h-1/2 w-full rounded-bl-[5px] border-b-[1.5px] border-l-[1.5px] border-input" />
        {last ? null : (
          <span className="absolute top-1/2 bottom-0 left-0 border-l-[1.5px] border-input" />
        )}
      </span>
      <span className="min-w-0 truncate text-muted-foreground">{sub.type}</span>
      <span className="ml-auto shrink-0 pl-1 text-[10.5px] tabular-nums text-muted-foreground/60">
        {shortAge(Math.max(0, now - sub.since))}
      </span>
      <span className="flex size-4 shrink-0 items-center justify-center">
        <StateMark state="working" />
      </span>
    </button>
  );
}

function HoverButton({
  label,
  onClick,
  children,
}: {
  label: string;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    // Above the row's own button, which covers the whole row.
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      className="relative z-10 flex size-5 shrink-0 cursor-pointer items-center justify-center rounded-[5px] text-muted-foreground outline-none transition-colors hover:bg-foreground/[0.08] hover:text-foreground focus-visible:ring-2 focus-visible:ring-primary/40"
    >
      {children}
    </button>
  );
}

const PIN_PATH =
  "M9.5 2.5 13.5 6.5 11 7.5 8.5 10 8 13 3 8 6 7.5 8.5 5 9.5 2.5ZM5.5 10.5 2.5 13.5";

function Row({
  row,
  now,
  showSpace,
  onClick,
  actions,
  peekable,
  subsFolded,
  onToggleSubs,
}: {
  row: AgentRow;
  now: number;
  showSpace: boolean;
  onClick: () => void;
  actions?: RowActions;
  peekable: boolean;
  subsFolded: boolean;
  onToggleSubs: () => void;
}) {
  const age = row.since > 0 ? shortAge(Math.max(0, now - row.since)) : "";
  const urgent = row.state === "needs-you" || row.state === "done";
  const leafId = row.target?.leafId ?? null;
  const canPeek =
    peekable && leafId !== null && !row.shownTab && actions !== undefined;
  const subs = row.subagents.length;
  const label = `${displayAgent(row.agent)}: ${STATE_LABEL[row.state].toLowerCase()}`;
  const button = (
    <div
      className={cn(
        "group/agent-row relative flex h-7 w-full items-center gap-2 rounded-md px-2 text-[12px] transition-colors duration-[var(--dur-fast)]",
        row.current
          ? "bg-foreground/[0.07] dark:bg-foreground/[0.09]"
          : "hover:bg-foreground/[0.045]",
      )}
    >
      {/* Covers the row so a click anywhere goes to the agent; the row's own buttons sit above it. */}
      <button
        type="button"
        onClick={onClick}
        aria-current={row.current || undefined}
        aria-label={`${row.title}, ${label}`}
        title={label}
        className="absolute inset-0 cursor-pointer rounded-md outline-none focus-visible:ring-2 focus-visible:ring-primary/40"
      />
      <AgentIcon agent={row.agent} size={14} className="shrink-0" />
      <span
        className={cn(
          "min-w-0 truncate",
          urgent
            ? "font-medium text-foreground"
            : row.state === "idle"
              ? "text-muted-foreground"
              : "text-foreground/90",
        )}
      >
        {row.title}
      </span>
      {showSpace ? (
        <span className="min-w-0 shrink-[2] truncate text-[11px] text-muted-foreground/60">
          {row.spaceName}
        </span>
      ) : null}
      {subs > 0 ? (
        <HoverButton
          label={subsFolded ? "Show sub-agents" : "Hide sub-agents"}
          onClick={onToggleSubs}
        >
          <span className="flex items-center gap-0.5 text-[10.5px] tabular-nums">
            <HugeiconsIcon
              icon={subsFolded ? ArrowRight01Icon : ArrowDown01Icon}
              size={11}
              strokeWidth={2}
            />
            {subsFolded ? subs : null}
          </span>
        </HoverButton>
      ) : null}
      <span
        className={cn(
          "ml-auto shrink-0 pl-1 text-[10.5px] tabular-nums text-muted-foreground/60",
          actions && leafId !== null && "group-hover/agent-row:hidden",
        )}
      >
        {age}
      </span>
      {actions && leafId !== null ? (
        <span className="ml-auto hidden shrink-0 items-center gap-0.5 group-hover/agent-row:flex">
          {canPeek ? (
            <HoverButton
              label="Peek without leaving this tab"
              onClick={() => actions.peek(leafId)}
            >
              <svg
                aria-hidden="true"
                viewBox="0 0 16 16"
                width={13}
                height={13}
                fill="none"
                stroke="currentColor"
                strokeWidth={1.3}
              >
                <path d="M1.5 8S4 3.5 8 3.5 14.5 8 14.5 8 12 12.5 8 12.5 1.5 8 1.5 8Z" />
                <circle cx="8" cy="8" r="2" />
              </svg>
            </HoverButton>
          ) : null}
          <HoverButton
            label={row.pinnedAt !== null ? "Unpin" : "Pin to the top"}
            onClick={() => actions.togglePin(leafId)}
          >
            <svg
              aria-hidden="true"
              viewBox="0 0 16 16"
              width={13}
              height={13}
              fill={row.pinnedAt !== null ? "currentColor" : "none"}
              stroke="currentColor"
              strokeWidth={1.3}
              strokeLinecap="round"
              strokeLinejoin="round"
            >
              <path d={PIN_PATH} />
            </svg>
          </HoverButton>
        </span>
      ) : null}
      <span className="flex size-4 shrink-0 items-center justify-center">
        <StateMark state={row.state} />
      </span>
    </div>
  );
  if (!actions || leafId === null) return button;
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>{button}</ContextMenuTrigger>
      <ContextMenuContent className="w-48">
        <ContextMenuItem onSelect={onClick}>Go to</ContextMenuItem>
        <ContextMenuItem
          disabled={!canPeek}
          onSelect={() => actions.peek(leafId)}
        >
          Peek
        </ContextMenuItem>
        {subs > 0 ? (
          <ContextMenuItem
            onSelect={() => {
              onClick();
              actions.showSubagents(leafId);
            }}
          >
            View sub-agents
          </ContextMenuItem>
        ) : null}
        <ContextMenuSeparator />
        <ContextMenuItem onSelect={() => actions.togglePin(leafId)}>
          {row.pinnedAt !== null ? "Unpin" : "Pin to the top"}
        </ContextMenuItem>
        {row.state === "done" ? (
          <ContextMenuItem onSelect={() => actions.markRead(leafId)}>
            Mark as read
          </ContextMenuItem>
        ) : (
          <ContextMenuItem
            disabled={row.state !== "idle"}
            onSelect={() => actions.markUnread(leafId)}
          >
            Mark as unread
          </ContextMenuItem>
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
}
