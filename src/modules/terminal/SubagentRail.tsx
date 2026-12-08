import { Spinner } from "@/components/ui/spinner";
import { cn } from "@/lib/utils";
import { shortAge } from "@/modules/agent-list/lib/agentList";
import { ArrowLeft01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  type RailSub,
  railCapacity,
  railLayout,
  useLeafSubagents,
  useSubagentRail,
} from "./lib/subagentRail";
import { type FeedItem, useSubagentFeed } from "./lib/useSubagentFeed";
import { PANE_HEADER_HEIGHT } from "./PaneHeader";

const CONNECTOR_PX = 28;
const AGE_TICK_MS = 10_000;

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

function age(sub: RailSub, now: number): string {
  const end = sub.endedAt ?? now;
  return shortAge(Math.max(0, end - sub.startedAt));
}

function firstLine(text: string): string {
  return text.trim().split("\n", 1)[0] ?? "";
}

function SubState({ state }: { state: RailSub["state"] }) {
  return state === "running" ? (
    <Spinner
      aria-label="Running"
      className="size-3 shrink-0 text-emerald-500"
    />
  ) : (
    <span
      role="img"
      aria-label="Done"
      className="size-[7px] shrink-0 rounded-full bg-sky-500"
    />
  );
}

/** Claude's internal step that hands the result back to the parent. */
const HANDBACK_TOOL = "SubagentHandback";

function FeedLine({ item, full }: { item: FeedItem; full: boolean }) {
  if (item.role === "tool" && item.name === HANDBACK_TOOL) return null;
  if (item.role === "tool") {
    return (
      <div className={cn(full && "py-0.5")}>
        <div className={cn("truncate", item.error && "text-destructive")}>
          <span className="text-muted-foreground/70">› </span>
          <span className="text-foreground/90">{item.name}</span>
          {item.summary ? (
            <span className="text-muted-foreground"> {item.summary}</span>
          ) : null}
        </div>
        {full && item.result ? (
          <div className="line-clamp-4 whitespace-pre-wrap pl-3 text-muted-foreground/70">
            {item.result}
          </div>
        ) : null}
      </div>
    );
  }
  const text = full ? item.text.trim() : firstLine(item.text);
  if (!text) return null;
  return (
    <div
      className={cn(
        full ? "whitespace-pre-wrap py-0.5" : "truncate",
        item.role === "assistant"
          ? "text-foreground/80"
          : "text-muted-foreground",
      )}
    >
      {text}
    </div>
  );
}

/** A sub-agent's card: what it was asked and its latest steps, newest at the bottom. */
function SubCard({
  leafId,
  sub,
  active,
  expanded,
  onOpen,
  onBack,
}: {
  leafId: number;
  sub: RailSub;
  active: boolean;
  expanded: boolean;
  onOpen: () => void;
  onBack: () => void;
}) {
  const { items, task, meta } = useSubagentFeed(
    leafId,
    sub.id,
    sub.state === "running",
    active,
  );
  const now = useNow(active && sub.state === "running");
  const steps = task ? items.slice(1) : items;
  const feedRef = useRef<HTMLDivElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: new steps scroll the full view to the bottom
  useLayoutEffect(() => {
    const feed = feedRef.current;
    if (expanded && feed) feed.scrollTop = feed.scrollHeight;
  }, [expanded, steps.length]);
  return (
    <div
      data-rail-anchor={sub.id}
      data-rail-state={sub.state}
      className={cn(
        "flex min-h-0 flex-col overflow-hidden rounded-[10px] border bg-background",
        expanded ? "flex-1" : "min-h-[132px] flex-1",
        sub.state === "running" ? "border-border" : "border-border/60",
      )}
    >
      <button
        type="button"
        onClick={expanded ? onBack : onOpen}
        onMouseDown={(event) => event.preventDefault()}
        title={
          expanded ? "Back to all sub-agents" : "Show this sub-agent alone"
        }
        className="flex h-[30px] shrink-0 cursor-pointer items-center gap-2 border-b border-border px-2.5 text-left text-[12px] outline-none hover:bg-foreground/[0.04] focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-primary/40"
      >
        {expanded ? (
          <HugeiconsIcon
            icon={ArrowLeft01Icon}
            size={13}
            strokeWidth={2}
            className="shrink-0 text-muted-foreground"
          />
        ) : null}
        <span className="min-w-0 truncate font-medium text-foreground">
          {sub.type}
        </span>
        {meta.model ? (
          <span className="shrink-0 text-[10.5px] text-muted-foreground/70">
            {meta.model}
          </span>
        ) : null}
        <span className="ml-auto shrink-0 text-[10.5px] tabular-nums text-muted-foreground/70">
          {age(sub, now)}
        </span>
        <SubState state={sub.state} />
      </button>
      {meta.description || task ? (
        <div
          className={cn(
            "shrink-0 px-2.5 pt-1.5 text-[11.5px] leading-snug text-muted-foreground",
            expanded
              ? "max-h-28 overflow-y-auto whitespace-pre-wrap"
              : "line-clamp-2",
          )}
          title={task ?? meta.description}
        >
          {expanded
            ? (task ?? meta.description)
            : (meta.description ?? firstLine(task ?? ""))}
        </div>
      ) : null}
      <div
        ref={feedRef}
        className={cn(
          "flex min-h-0 flex-1 flex-col px-2.5 pt-1 pb-2 font-mono text-[11px] leading-[1.55]",
          expanded ? "overflow-y-auto" : "justify-end overflow-hidden",
        )}
      >
        {steps.length === 0 ? (
          <div className="text-muted-foreground/60">
            {sub.state === "running" ? "Starting..." : "No steps recorded"}
          </div>
        ) : (
          steps.map((item, index) => (
            // Transcript entries carry no ids; their position is stable as the feed only grows.
            // biome-ignore lint/suspicious/noArrayIndexKey: see above
            <FeedLine key={index} item={item} full={expanded} />
          ))
        )}
      </div>
    </div>
  );
}

function ListRow({
  sub,
  now,
  onPick,
}: {
  sub: RailSub;
  now: number;
  onPick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onPick}
      onMouseDown={(event) => event.preventDefault()}
      title="Show as a card"
      className="flex h-[26px] w-full shrink-0 cursor-pointer items-center gap-2 rounded-md px-2 text-left text-[11.5px] outline-none hover:bg-foreground/[0.06] focus-visible:ring-2 focus-visible:ring-primary/40"
    >
      <span className="flex size-3 shrink-0 items-center justify-center">
        <SubState state={sub.state} />
      </span>
      <span
        className={cn(
          "min-w-0 truncate",
          sub.state === "running"
            ? "text-foreground/90"
            : "text-muted-foreground",
        )}
      >
        {sub.type}
      </span>
      <span className="ml-auto shrink-0 text-[10.5px] tabular-nums text-muted-foreground/60">
        {age(sub, now)}
      </span>
    </button>
  );
}

type Anchor = { id: string; y: number; state: string };

const TRUNK_X = 9;
const ELBOW = 5;

function branchClass(state: string): string {
  return state === "running"
    ? "terax-rail-flow stroke-emerald-500/80"
    : state === "list"
      ? "stroke-muted-foreground/40"
      : "stroke-sky-500/55";
}

/**
 * A tree from the agent's header into the rail: one trunk down the gap and a
 * rounded branch into each card (and one into the list), like the sidebar's
 * sub-agent rows. A running sub-agent's branch flows (stepped, paused with the
 * window); a finished one is still.
 */
function Connectors({ anchors }: { anchors: Anchor[] }) {
  const y0 = PANE_HEADER_HEIGHT / 2;
  const w = CONNECTOR_PX;
  const last = anchors.reduce((max, anchor) => Math.max(max, anchor.y), y0);
  return (
    <svg
      aria-hidden="true"
      className="absolute inset-0 h-full w-full overflow-visible"
      fill="none"
      strokeWidth={1.5}
      strokeLinecap="round"
    >
      <path
        d={`M0 ${y0} H${TRUNK_X - ELBOW} Q${TRUNK_X} ${y0} ${TRUNK_X} ${y0 + ELBOW} V${last - ELBOW}`}
        className="stroke-muted-foreground/35"
      />
      {anchors.map((anchor) => (
        <path
          key={anchor.id}
          d={
            anchor.y <= y0 + ELBOW
              ? `M${TRUNK_X - ELBOW} ${y0} H${w}`
              : `M${TRUNK_X} ${anchor.y - ELBOW} Q${TRUNK_X} ${anchor.y} ${TRUNK_X + ELBOW} ${anchor.y} H${w}`
          }
          className={branchClass(anchor.state)}
        />
      ))}
      <circle cx={1} cy={y0} r={2.5} className="fill-[var(--pane-focus)]" />
      {anchors.map((anchor) => (
        <circle
          key={anchor.id}
          cx={w - 1}
          cy={anchor.y}
          r={2}
          className={
            anchor.state === "running"
              ? "fill-emerald-500"
              : anchor.state === "list"
                ? "fill-muted-foreground/50"
                : "fill-sky-500/70"
          }
        />
      ))}
    </svg>
  );
}

/**
 * The sub-agents of a pane's agent beside it: a column of live cards (as many
 * as fit, at most four), the rest in a compact list that swaps one in when
 * clicked, and curves tying them to the agent. Shown once the user opens it
 * and while there are sub-agents; it narrows the terminal, or floats over a
 * pane too narrow to share (container queries on the pane's cell).
 */
export default function SubagentRail({
  leafId,
  tabVisible,
}: {
  leafId: number;
  tabVisible: boolean;
}) {
  const subs = useLeafSubagents(leafId);
  const open = useSubagentRail((s) => s.open[leafId] === true);
  const focus = useSubagentRail((s) => s.focus[leafId] ?? null);
  const picked = useSubagentRail((s) => s.picked[leafId]);
  const setFocus = useSubagentRail((s) => s.setFocus);
  const pick = useSubagentRail((s) => s.pick);
  const shown = open && subs.length > 0;

  const columnRef = useRef<HTMLElement>(null);
  const [height, setHeight] = useState(0);
  const [anchors, setAnchors] = useState<Anchor[]>([]);

  useLayoutEffect(() => {
    const column = columnRef.current;
    if (!shown || !column) return;
    const measure = () => setHeight(column.clientHeight);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(column);
    return () => observer.disconnect();
  }, [shown]);

  const focused = focus ? subs.find((sub) => sub.id === focus) : undefined;
  const capacity = railCapacity(height || 600, subs.length);
  const { cards, overflow } = useMemo(
    () => railLayout(subs, capacity, picked ?? []),
    [subs, capacity, picked],
  );
  const now = useNow(shown && tabVisible && overflow.length > 0);

  const layoutKey = `${focused?.id ?? ""}|${cards.map((c) => `${c.id}:${c.state}`).join(",")}|${overflow.length}|${height}`;
  // biome-ignore lint/correctness/useExhaustiveDependencies: anchors follow the cards' layout, summarised by layoutKey
  useLayoutEffect(() => {
    const column = columnRef.current;
    if (!shown || !column) return;
    const next: Anchor[] = [];
    for (const el of column.querySelectorAll<HTMLElement>(
      "[data-rail-anchor]",
    )) {
      next.push({
        id: el.dataset.railAnchor ?? "",
        y: el.offsetTop + PANE_HEADER_HEIGHT / 2,
        state: el.dataset.railState ?? "done",
      });
    }
    setAnchors(next);
  }, [shown, layoutKey]);

  if (!shown) return null;
  return (
    // Beside the terminal, 240 px wide (300 in wide panes); a pane under 560 px
    // keeps its terminal width and gets the rail floating over its right side.
    <div className="flex h-full shrink-0 @max-[559px]/cell:absolute @max-[559px]/cell:inset-y-0 @max-[559px]/cell:right-0 @max-[559px]/cell:z-20">
      <div
        className="relative h-full shrink-0 bg-[var(--pane-canvas)]"
        style={{ width: CONNECTOR_PX }}
      >
        <Connectors anchors={anchors} />
      </div>
      <section
        ref={columnRef}
        aria-label="Sub-agents"
        className="relative flex h-full w-[240px] shrink-0 flex-col gap-2 bg-[var(--pane-canvas)] @min-[900px]/cell:w-[300px]"
      >
        {focused ? (
          <SubCard
            key={focused.id}
            leafId={leafId}
            sub={focused}
            active={tabVisible}
            expanded
            onOpen={() => {}}
            onBack={() => setFocus(leafId, null)}
          />
        ) : (
          <>
            {cards.map((sub) => (
              <SubCard
                key={sub.id}
                leafId={leafId}
                sub={sub}
                active={tabVisible}
                expanded={false}
                onOpen={() => setFocus(leafId, sub.id)}
                onBack={() => {}}
              />
            ))}
            {overflow.length > 0 ? (
              <div
                data-rail-anchor="list"
                data-rail-state="list"
                className="flex max-h-[156px] shrink-0 flex-col overflow-hidden rounded-[10px] border border-border/60 bg-background"
              >
                <div className="flex h-[26px] shrink-0 items-center px-2.5 text-[11px] font-medium text-muted-foreground">
                  {overflow.length} more
                  <span className="ml-1 text-muted-foreground/60">
                    · click to show
                  </span>
                </div>
                <div className="min-h-0 overflow-y-auto px-0.5 pb-0.5">
                  {overflow.map((sub) => (
                    <ListRow
                      key={sub.id}
                      sub={sub}
                      now={now}
                      onPick={() => pick(leafId, sub.id)}
                    />
                  ))}
                </div>
              </div>
            ) : null}
          </>
        )}
      </section>
    </div>
  );
}
