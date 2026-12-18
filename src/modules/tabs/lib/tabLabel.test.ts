import { describe, expect, it } from "vitest";
import {
  dynamicTitleOf,
  labelFor,
  MAX_DYNAMIC_TITLE,
  tooltipFor,
} from "./tabLabel";
import type { TerminalTab } from "./useTabs";

function terminalTab(over: Partial<TerminalTab> = {}): TerminalTab {
  return {
    id: 1,
    kind: "terminal",
    spaceId: "default",
    title: "shell",
    paneTree: { kind: "leaf", id: 2 },
    activeLeafId: 2,
    ...over,
  };
}

describe("labelFor (terminal tabs)", () => {
  it("derives the label from the last cwd segment", () => {
    expect(labelFor(terminalTab({ cwd: "/Users/me/projects/terax-ai" }))).toBe(
      "terax-ai",
    );
  });

  it("falls back to the title when there is no cwd", () => {
    expect(labelFor(terminalTab({ title: "private" }))).toBe("private");
  });

  it("prefers a custom title over the cwd-derived name", () => {
    expect(
      labelFor(
        terminalTab({
          cwd: "/Users/me/projects/terax-ai",
          customTitle: "Server",
        }),
      ),
    ).toBe("Server");
  });

  it("keeps the custom title after the cwd changes (survives cd)", () => {
    const renamed = terminalTab({ cwd: "/Users/me/a", customTitle: "Server" });
    const afterCd = { ...renamed, cwd: "/Users/me/b/c" };
    expect(labelFor(afterCd)).toBe("Server");
  });

  it("handles Windows-style cwd separators", () => {
    expect(labelFor(terminalTab({ cwd: "C:\\Users\\me\\proj" }))).toBe("proj");
  });
});

describe("labelFor (dynamic titles)", () => {
  it("shows the program title over the cwd name", () => {
    expect(
      labelFor(terminalTab({ cwd: "/Users/me/proj" }), "vim main.rs"),
    ).toBe("vim main.rs");
  });

  it("truncates long titles with an ellipsis", () => {
    const label = labelFor(terminalTab(), "a".repeat(60));
    expect(Array.from(label)).toHaveLength(MAX_DYNAMIC_TITLE);
    expect(label.endsWith("…")).toBe(true);
  });

  it("a manual rename wins over the program title", () => {
    expect(labelFor(terminalTab({ customTitle: "Server" }), "htop")).toBe(
      "Server",
    );
  });

  it("prefixes agent tabs with the launcher label", () => {
    const tab = terminalTab({ cwd: "/Users/me/proj", agentLabel: "Claude" });
    expect(labelFor(tab, "Fix login bug")).toBe("Claude · Fix login bug");
    expect(labelFor(tab)).toBe("Claude · proj");
    expect(labelFor(terminalTab({ agentLabel: "Claude" }))).toBe("Claude");
  });

  it("does not repeat the agent name the title already carries", () => {
    const tab = terminalTab({ agentLabel: "Claude" });
    expect(labelFor(tab, "Claude Code")).toBe("Claude Code");
  });

  it("a manual rename wins over the agent label", () => {
    const tab = terminalTab({ agentLabel: "Claude", customTitle: "Reviewer" });
    expect(labelFor(tab, "Fix login bug")).toBe("Reviewer");
  });

  it("keeps stored titles for non-terminal tabs", () => {
    expect(
      labelFor(
        {
          id: 3,
          kind: "settings",
          spaceId: "default",
          title: "Settings",
          section: "general",
        },
        "ignored",
      ),
    ).toBe("Settings");
  });
});

describe("dynamicTitleOf", () => {
  it("follows the active leaf of a split tab", () => {
    const tab = terminalTab({
      paneTree: {
        kind: "split",
        id: 9,
        dir: "row",
        children: [
          { kind: "leaf", id: 2 },
          { kind: "leaf", id: 5 },
        ],
      },
      activeLeafId: 5,
    });
    expect(dynamicTitleOf(tab, { 2: "left", 5: "right" })).toBe("right");
    expect(dynamicTitleOf(tab, { 2: "left" })).toBeNull();
  });
});

describe("tooltipFor", () => {
  it("shows the untruncated label and the cwd", () => {
    const long = "b".repeat(60);
    const tab = terminalTab({ cwd: "/Users/me/proj", agentLabel: "Claude" });
    expect(tooltipFor(tab, long)).toBe(`Claude · ${long}\n/Users/me/proj`);
  });

  it("omits the cwd line when there is none", () => {
    expect(tooltipFor(terminalTab({ title: "shell" }))).toBe("shell");
  });
});
