import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { AgentsView } from "./AgentsPanel";
import {
  type AgentRow,
  type AgentSort,
  buildAgentRows,
  type ListAgent,
} from "./lib/agentList";

const tabs = [
  { id: 1, spaceId: "a", title: "api", leaves: [10], activeLeafId: 10 },
  { id: 2, spaceId: "a", title: "web", leaves: [20], activeLeafId: 20 },
  { id: 3, spaceId: "b", title: "docs", leaves: [30], activeLeafId: 30 },
  { id: 4, spaceId: "b", title: "infra", leaves: [40], activeLeafId: 40 },
];
const spaces = [
  { id: "a", name: "Alpha" },
  { id: "b", name: "Beta" },
];

function agent(state: ListAgent["state"]): ListAgent {
  return {
    agent: "claude",
    state,
    waitingReason: null,
    startedAt: 0,
    stateSince: 1000,
    attentionSince: null,
  };
}

function rowsFor(docs: ListAgent["state"] = "done"): AgentRow[] {
  return buildAgentRows({
    agents: {
      10: agent("working"),
      20: agent("needs-approval"),
      30: agent(docs),
      40: agent("starting"),
    },
    tabs,
    spaces,
    activeTabId: 4,
    local: null,
  });
}

function render(rows: AgentRow[], sort: AgentSort = "priority"): string {
  return renderToString(
    createElement(AgentsView, {
      rows,
      sort,
      now: 1000 + 5 * 60_000,
      onToggleSort: () => {},
      onActivate: () => {},
    }),
  );
}

function expectInOrder(html: string, texts: string[]): void {
  const at = texts.map((text) => html.indexOf(`>${text}<`));
  expect(at.every((index) => index >= 0)).toBe(true);
  expect([...at].sort((a, b) => a - b)).toEqual(at);
}

describe("AgentsView", () => {
  it("explains itself when no agent runs", () => {
    expect(render([])).toContain("No agents running");
  });

  it("lists agents under their state, most urgent first", () => {
    const html = render(rowsFor());
    expectInOrder(html, [
      "Needs you",
      "web",
      "Done",
      "docs",
      "Working",
      "api",
      "Idle",
      "infra",
    ]);
    expect(html.match(/aria-current="true"/g)).toHaveLength(1);
    expect(html).toContain(">5m<");
  });

  it("groups by space in space order", () => {
    const html = render(rowsFor(), "space");
    expectInOrder(html, ["Alpha", "api", "web", "Beta", "docs", "infra"]);
    expect(html).not.toContain(">Needs you<");
  });

  it("moves a finished agent to idle once its pane has been looked at", () => {
    const html = render(rowsFor("idle"));
    expect(html).not.toContain(">Done<");
    expectInOrder(html, ["Idle", "docs"]);
  });
});
