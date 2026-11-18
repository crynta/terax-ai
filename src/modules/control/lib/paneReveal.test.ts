import type { Tab } from "@/modules/tabs/lib/useTabs";
import { describe, expect, it } from "vitest";
import {
  PaneRevealError,
  parsePaneReveal,
  revealTone,
  tabOfLeaf,
} from "./paneReveal";

const tabs: Tab[] = [
  {
    id: 20,
    kind: "editor",
    spaceId: "s",
    title: "main.rs",
    path: "/workspace/main.rs",
    dirty: false,
    preview: false,
  },
  {
    id: 10,
    kind: "terminal",
    spaceId: "agents",
    title: "agent",
    paneTree: {
      kind: "split",
      id: 11,
      dir: "row",
      children: [
        { kind: "leaf", id: 12 },
        { kind: "leaf", id: 13 },
      ],
    },
    activeLeafId: 12,
  },
];

describe("parsePaneReveal", () => {
  it("reads the pane and the agent state", () => {
    expect(parsePaneReveal({ pane_id: 13, state: "input" })).toEqual({
      paneId: 13,
      state: "input",
    });
    expect(parsePaneReveal({ pane_id: 0 })).toEqual({ paneId: 0, state: null });
  });

  it("refuses anything else", () => {
    for (const params of [
      null,
      "13",
      {},
      { pane_id: -1 },
      { pane_id: 1.5 },
      { pane_id: "13" },
      { pane_id: 13, state: "rm -rf" },
      { pane_id: 13, state: 3 },
    ]) {
      expect(() => parsePaneReveal(params)).toThrow(PaneRevealError);
    }
  });
});

describe("revealTone", () => {
  it("is orange whenever input is needed", () => {
    expect(revealTone("input", undefined)).toBe("input");
    expect(revealTone("running", "attention")).toBe("input");
    expect(revealTone(null, "attention")).toBe("input");
  });

  it("follows the reported state, then Terax's own", () => {
    expect(revealTone("done", "working")).toBe("done");
    expect(revealTone("running", undefined)).toBe("running");
    expect(revealTone(null, "finished")).toBe("done");
    expect(revealTone(null, "working")).toBe("running");
    expect(revealTone("idle", "idle")).toBe("neutral");
    expect(revealTone(null, undefined)).toBe("neutral");
  });
});

describe("tabOfLeaf", () => {
  it("finds the terminal tab that holds the pane", () => {
    expect(tabOfLeaf(tabs, 13)?.id).toBe(10);
    expect(tabOfLeaf(tabs, 20)).toBeNull();
    expect(tabOfLeaf(tabs, 99)).toBeNull();
  });
});
