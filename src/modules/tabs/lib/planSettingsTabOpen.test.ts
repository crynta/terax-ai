import { describe, expect, it } from "vitest";
import {
  canReplaceLastTab,
  planSettingsTabOpen,
  planSingleTabClose,
  type SettingsPageTab,
  type Tab,
} from "./useTabs";

function term(id: number, spaceId = "a"): Tab {
  return {
    id,
    kind: "terminal",
    spaceId,
    title: "shell",
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
  };
}

function settings(id: number, over: Partial<SettingsPageTab> = {}): Tab {
  return {
    id,
    kind: "settings",
    spaceId: "a",
    title: "Settings",
    section: "general",
    ...over,
  };
}

function counter(start = 100): () => number {
  let n = start;
  return () => n++;
}

describe("planSettingsTabOpen", () => {
  it("opens a new Settings tab on the requested section", () => {
    const plan = planSettingsTabOpen([term(1)], "models", "a", counter());
    expect(plan.targetId).toBe(100);
    expect(plan.tabs[1]).toEqual({
      id: 100,
      kind: "settings",
      spaceId: "a",
      title: "Settings",
      section: "models",
    });
  });

  it("defaults a new tab to General", () => {
    const plan = planSettingsTabOpen([term(1)], undefined, "a", counter());
    expect(plan.tabs[1]).toMatchObject({ section: "general" });
  });

  it("focuses the existing tab without changing state", () => {
    const tabs = [term(1), settings(2)];
    const plan = planSettingsTabOpen(tabs, undefined, "a", counter());
    expect(plan).toEqual({ tabs, targetId: 2 });
    expect(planSettingsTabOpen(tabs, "general", "a", counter()).tabs).toBe(
      tabs,
    );
  });

  it("switches the existing tab to the requested section", () => {
    const plan = planSettingsTabOpen(
      [term(1), settings(2)],
      "agents",
      "a",
      counter(),
    );
    expect(plan.targetId).toBe(2);
    expect(plan.tabs).toHaveLength(2);
    expect(plan.tabs[1]).toMatchObject({ section: "agents" });
  });

  it("moves the single tab into the active space, keeping its section", () => {
    const plan = planSettingsTabOpen(
      [term(1), settings(2, { section: "themes" }), term(3, "b")],
      undefined,
      "b",
      counter(),
    );
    expect(plan.tabs.filter((t) => t.kind === "settings")).toHaveLength(1);
    expect(plan.tabs[1]).toMatchObject({ spaceId: "b", section: "themes" });
  });
});

describe("closing the Settings tab", () => {
  it("can be replaced when it is the last tab of its space", () => {
    const tab = settings(2);
    expect(canReplaceLastTab(tab)).toBe(true);
    const plan = planSingleTabClose([tab], 2, 2, counter());
    expect(plan?.tabs).toHaveLength(1);
    expect(plan?.tabs[0]).toMatchObject({
      kind: "terminal",
      spaceId: "a",
      cold: true,
    });
    expect(plan?.nextActiveId).toBe(plan?.tabs[0].id);
  });
});
