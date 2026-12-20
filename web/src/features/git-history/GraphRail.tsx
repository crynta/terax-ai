import type { GraphEdge, GraphRow } from "@/core/commands";
import type { JSX } from "@solidjs/web";
import { For } from "solid-js";

const LANE_WIDTH = 14;
const RAIL_PADDING_X = 8;
const MAX_VISIBLE_LANES = 6;

const STRAIGHT_WIDTH = 1.5;
const CURVE_WIDTH = 1.5;

function laneX(lane: number): number {
  return RAIL_PADDING_X + lane * LANE_WIDTH;
}

type Props = {
  row: GraphRow;
  rowHeight: number;
  width: number;
  active?: boolean;
};

function renderTopEdge(edge: GraphEdge, midY: number): JSX.Element | null {
  if (edge.kind === "straight") {
    const x = laneX(edge.lane);
    return (
      <line
        x1={x}
        y1={0}
        x2={x}
        y2={midY}
        stroke={edge.color}
        stroke-width={STRAIGHT_WIDTH}
        stroke-linecap="round"
      />
    );
  }
  if (edge.kind === "merge") {
    const xFrom = laneX(edge.fromLane);
    const xTo = laneX(edge.toLane);
    const c1y = midY * 0.55;
    return (
      <path
        d={`M ${xFrom} 0 C ${xFrom} ${c1y}, ${xTo} ${c1y}, ${xTo} ${midY}`}
        fill="none"
        stroke={edge.color}
        stroke-width={CURVE_WIDTH}
        stroke-linecap="round"
      />
    );
  }
  return null;
}

function renderBottomEdge(
  edge: GraphEdge,
  midY: number,
  bottomY: number,
): JSX.Element | null {
  if (edge.kind === "straight") {
    const x = laneX(edge.lane);
    return (
      <line
        x1={x}
        y1={midY}
        x2={x}
        y2={bottomY}
        stroke={edge.color}
        stroke-width={STRAIGHT_WIDTH}
        stroke-linecap="round"
      />
    );
  }
  if (edge.kind === "branch") {
    const xFrom = laneX(edge.fromLane);
    const xTo = laneX(edge.toLane);
    const c1y = midY + (bottomY - midY) * 0.45;
    return (
      <path
        d={`M ${xFrom} ${midY} C ${xFrom} ${c1y}, ${xTo} ${c1y}, ${xTo} ${bottomY}`}
        fill="none"
        stroke={edge.color}
        stroke-width={CURVE_WIDTH}
        stroke-linecap="round"
      />
    );
  }
  return null;
}

export function GraphRail(props: Props) {
  const midY = () => Math.round(props.rowHeight / 2);
  const nodeX = () => laneX(props.row.lane);
  const visible = (lane: number) => lane < MAX_VISIBLE_LANES;
  const fits = (edge: GraphEdge) =>
    edge.kind === "straight"
      ? visible(edge.lane)
      : visible(edge.fromLane) && visible(edge.toLane);
  const topEdges = () => props.row.topEdges.filter(fits);
  const bottomEdges = () => props.row.bottomEdges.filter(fits);

  return (
    <svg
      width={props.width}
      height={props.rowHeight}
      viewBox={`0 0 ${props.width} ${props.rowHeight}`}
      aria-hidden="true"
      class="shrink-0 overflow-visible"
    >
      <For each={topEdges()}>{(edge) => renderTopEdge(edge, midY())}</For>
      <For each={bottomEdges()}>
        {(edge) => renderBottomEdge(edge, midY(), props.rowHeight)}
      </For>
      {/* Commit node */}
      {visible(props.row.lane) ? (
        <circle
          cx={nodeX()}
          cy={midY()}
          r={props.active ? 4.6 : 3.6}
          fill={props.row.nodeColor}
          stroke="var(--background)"
          stroke-width={1.5}
        />
      ) : null}
      {props.active && visible(props.row.lane) ? (
        <circle
          cx={nodeX()}
          cy={midY()}
          r={6.5}
          fill="none"
          stroke={props.row.nodeColor}
          stroke-opacity={0.35}
          stroke-width={1.4}
        />
      ) : null}
      {props.row.laneCount > MAX_VISIBLE_LANES ? (
        <text
          x={props.width - 4}
          y={midY() + 3}
          text-anchor="end"
          class="fill-muted-foreground"
          style={{ "font-size": "8px" }}
        >
          +{props.row.laneCount - MAX_VISIBLE_LANES}
        </text>
      ) : null}
    </svg>
  );
}
