import { describe, expect, it } from "vitest";
import type { PaneNode } from "@/modules/terminal/lib/panes";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import { hydrateTabs, serializeTabs, type SerializedTab } from "./serialize";

function counter(start = 100): () => number {
  let n = start;
  return () => n++;
}

function leafIdsOf(node: PaneNode): number[] {
  return node.kind === "leaf" ? [node.id] : node.children.flatMap(leafIdsOf);
}

function term(over: Partial<Extract<Tab, { kind: "terminal" }>>): Tab {
  return {
    id: 1,
    kind: "terminal",
    spaceId: "s1",
    title: "shell",
    paneTree: { kind: "leaf", id: 2, cwd: "/a" },
    activeLeafId: 2,
    ...over,
  } as Tab;
}

describe("serializeTabs", () => {
  it("drops private terminals and transient kinds", () => {
    const tabs: Tab[] = [
      term({ id: 1 }),
      term({ id: 3, private: true }),
      {
        id: 5,
        kind: "git-diff",
        spaceId: "s1",
        title: "d",
        path: "/a/x",
        repoRoot: "/a",
        mode: "+",
        originalPath: null,
        preview: true,
      },
      {
        id: 7,
        kind: "editor",
        spaceId: "s1",
        title: "x",
        path: "/a/x.ts",
        dirty: false,
        preview: false,
      },
      {
        id: 9,
        kind: "settings",
        spaceId: "s1",
        title: "Settings",
        section: "models",
      },
    ];
    const out = serializeTabs(tabs);
    expect(out.map((t) => t.kind)).toEqual(["terminal", "editor"]);
  });

  it("persists an agent tab's launcher label apart from a custom title", () => {
    const [s] = serializeTabs([
      term({ title: "Claude", agentLabel: "Claude" }),
    ]);
    expect(s).not.toHaveProperty("customTitle");
    expect(s).toMatchObject({ agentLabel: "Claude" });
  });

  it("restores an agent tab's launcher label and keeps a rename in front", () => {
    const [agent, renamed] = hydrateTabs(
      serializeTabs([
        term({ title: "Claude", agentLabel: "Claude" }),
        term({ title: "Codex", agentLabel: "Codex", customTitle: "review" }),
      ]),
      "s1",
      counter(),
    );
    expect(agent).toMatchObject({ agentLabel: "Claude", title: "Claude" });
    expect(agent).not.toHaveProperty("customTitle");
    expect(renamed).toMatchObject({
      agentLabel: "Codex",
      customTitle: "review",
      title: "review",
    });
  });

  it("ignores a launcher label from disk that is not a short string", () => {
    const tree = { kind: "leaf" as const, cwd: "/a" };
    const restored = hydrateTabs(
      [
        { kind: "terminal", tree, agentLabel: 42 as unknown as string },
        { kind: "terminal", tree, agentLabel: "  " },
        { kind: "terminal", tree, agentLabel: "x".repeat(65) },
      ],
      "s1",
      counter(),
    );
    for (const tab of restored) {
      expect(tab).not.toHaveProperty("agentLabel");
      expect(tab.title).toBe("a");
    }
  });

  it("marks the active leaf in a split tree", () => {
    const tree: PaneNode = {
      kind: "split",
      id: 10,
      dir: "row",
      children: [
        { kind: "leaf", id: 11, cwd: "/a" },
        { kind: "leaf", id: 12, cwd: "/b" },
      ],
    };
    const [s] = serializeTabs([term({ paneTree: tree, activeLeafId: 12 })]);
    const node = s as Extract<SerializedTab, { kind: "terminal" }>;
    expect(node.tree.kind).toBe("split");
    if (node.tree.kind === "split") {
      expect(node.tree.children[1]).toMatchObject({ cwd: "/b", active: true });
      expect(node.tree.children[0]).not.toHaveProperty("active");
    }
  });
});

describe("hydrateTabs", () => {
  it("round-trips structure, cwd, blocks and active leaf", () => {
    const tree: PaneNode = {
      kind: "split",
      id: 10,
      dir: "col",
      children: [
        { kind: "leaf", id: 11, cwd: "/a" },
        { kind: "leaf", id: 12, cwd: "/b" },
      ],
    };
    const tabs: Tab[] = [
      term({
        paneTree: tree,
        activeLeafId: 12,
        blocks: true,
        customTitle: "x",
      }),
    ];
    const serialized = serializeTabs(tabs);
    const [restored] = hydrateTabs(serialized, "s2", counter());
    expect(restored.kind).toBe("terminal");
    if (restored.kind !== "terminal") return;

    expect(restored.spaceId).toBe("s2");
    expect(restored.cold).toBe(true);
    expect(restored.blocks).toBe(true);
    expect(restored.customTitle).toBe("x");
    expect(restored.paneTree.kind).toBe("split");

    const leaves = leafIdsOf(restored.paneTree);
    expect(new Set(leaves).size).toBe(2);
    expect(leaves).toContain(restored.activeLeafId);
    // active leaf was the second one, which carried /b
    expect(restored.cwd).toBe("/b");
  });

  it("allocates fresh, unique, monotonic ids across all tabs and leaves", () => {
    const tree: PaneNode = {
      kind: "split",
      id: 10,
      dir: "row",
      children: [
        { kind: "leaf", id: 11, cwd: "/a" },
        { kind: "leaf", id: 12, cwd: "/b" },
      ],
    };
    const serialized = serializeTabs([
      term({ id: 1, paneTree: tree, activeLeafId: 11 }),
      term({ id: 2 }),
    ]);
    const restored = hydrateTabs(serialized, "s1", counter(100));

    const ids: number[] = [];
    for (const t of restored) {
      ids.push(t.id);
      if (t.kind === "terminal") ids.push(...leafIdsOf(t.paneTree));
    }
    expect(new Set(ids).size).toBe(ids.length);
    expect(Math.min(...ids)).toBeGreaterThanOrEqual(100);
  });

  it("returns empty for corrupted input without throwing", () => {
    expect(hydrateTabs([] as SerializedTab[], "s1", counter())).toEqual([]);
    expect(
      hydrateTabs(null as unknown as SerializedTab[], "s1", counter()),
    ).toEqual([]);
  });

  it("round-trips docView and loads old editor tabs without it", () => {
    const tab = {
      id: 1,
      kind: "editor",
      spaceId: "s1",
      title: "a.html",
      path: "/a/a.html",
      dirty: false,
      preview: false,
      docView: "split",
    } as Tab;
    const ser = serializeTabs([tab]);
    expect(ser).toEqual([
      { kind: "editor", path: "/a/a.html", docView: "split" },
    ]);
    const back = hydrateTabs(ser, "s1", counter());
    expect((back[0] as { docView?: string }).docView).toBe("split");
    const old = hydrateTabs(
      [{ kind: "editor", path: "/a/a.html" }],
      "s1",
      counter(),
    );
    expect((old[0] as { docView?: string }).docView).toBeUndefined();
    const bad = hydrateTabs(
      [{ kind: "editor", path: "/a/a.html", docView: "zzz" } as never],
      "s1",
      counter(),
    );
    expect((bad[0] as { docView?: string }).docView).toBeUndefined();
    expect(serializeTabs([{ ...tab, docView: "code" } as Tab])).toEqual([
      { kind: "editor", path: "/a/a.html" },
    ]);
  });

  it("round-trips Untitled tabs by scratch id, title and language", () => {
    const scratchId = "0123456789abcdef0123456789abcdef";
    const tab = {
      id: 4,
      kind: "editor",
      spaceId: "s1",
      title: "Untitled-2",
      path: "",
      dirty: false,
      preview: false,
      overrideLanguage: "json",
      untitled: { scratchId, empty: false },
    } as Tab;
    const ser = serializeTabs([tab]);
    expect(ser).toEqual([
      { kind: "editor", scratchId, title: "Untitled-2", language: "json" },
    ]);
    const [back] = hydrateTabs(ser, "s3", counter());
    expect(back).toMatchObject({
      kind: "editor",
      spaceId: "s3",
      cold: true,
      title: "Untitled-2",
      path: "",
      preview: false,
      overrideLanguage: "json",
      untitled: { scratchId },
    });
    expect(
      (back as { untitled?: { empty?: boolean } }).untitled?.empty,
    ).toBeUndefined();
  });

  it("drops Untitled entries with a malformed scratch id", () => {
    const out = hydrateTabs(
      [
        { kind: "editor", scratchId: "../../etc/passwd", title: "x" },
        { kind: "editor", scratchId: 7, title: "x" } as never,
        { kind: "editor", path: "/a/kept.ts" },
      ],
      "s1",
      counter(),
    );
    expect(out.map((t) => t.title)).toEqual(["kept.ts"]);
  });

  it("still hydrates the pre-Untitled editor format", () => {
    const [old] = hydrateTabs(
      [{ kind: "editor", path: "/a/old.ts" }],
      "s1",
      counter(),
    );
    expect(old).toMatchObject({
      kind: "editor",
      path: "/a/old.ts",
      title: "old.ts",
    });
    expect("untitled" in old).toBe(false);
  });

  it("hydrates editor/preview/markdown as cold with derived titles", () => {
    const serialized: SerializedTab[] = [
      { kind: "editor", path: "/a/foo.ts" },
      { kind: "preview", url: "http://localhost:5173/x" },
      { kind: "markdown", path: "/a/README.md" },
    ];
    const out = hydrateTabs(serialized, "s1", counter());
    expect(out.every((t) => t.cold === true)).toBe(true);
    expect(out.map((t) => t.title)).toEqual([
      "foo.ts",
      "localhost:5173",
      "README.md",
    ]);
  });
});
