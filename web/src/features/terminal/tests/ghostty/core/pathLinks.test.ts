import { expect, it, vi } from "vitest";
import { ViewportLinkResolver } from "../../../ghostty/core/ViewportLinkResolver";
import { openTerminalLink } from "../../../openTerminalLink";

const native = vi.hoisted(() => ({
  stat: vi.fn(),
  reveal: vi.fn(),
  inform: vi.fn(),
  editor: vi.fn(),
}));
vi.mock("@/core/commands", () => ({ commands: { fsStat: native.stat } }));
vi.mock("@tauri-apps/plugin-opener", () => ({
  revealItemInDir: native.reveal,
}));
vi.mock("@/ui/toast", () => ({ toast: native.inform }));

const bundle =
  "/Users/tester/Dev/terax-ai/builds/Agents Preview 2/Terax Preview.app";
function grid(lines: string[], soft = false) {
  const cols = Math.max(...lines.map((s) => s.length));
  const rows = lines.length;
  const resolver = new ViewportLinkResolver({
    linkSource: () => ({
      cols,
      rows,
      revision: 1,
      origin: 0,
      cellCount: cols * rows,
      linkIds: new Uint32Array(cols * rows),
      rowWrapped: [false, soft],
      hyperlinkAt: () => null,
      readLines: () =>
        new Map(lines.map((line, i) => [i, { cells: [...line.padEnd(cols)] }])),
    }),
  });
  return {
    at(row: number, col: number) {
      const hit = resolver.at(row, col);
      if (!hit) throw Error(`No hit at ${row}, ${col}`);
      return hit;
    },
  };
}
const context = { cwd: "/tmp", focus() {}, isCurrent: () => true };
const local = { kind: "local" } as const;

it.each([
  [[bundle], false],
  [[bundle.slice(0, 49), bundle.slice(49)], true],
  [[bundle.slice(0, 49), `    ${bundle.slice(49)}`], false],
  [[bundle.slice(0, -12), "  Preview.app"], false],
] as const)(
  "reveals the existing bundle from either end of %j",
  async (lines, soft) => {
    vi.clearAllMocks();
    native.stat.mockImplementation(async (path) => {
      if (path === bundle || path.endsWith("/Agents")) return { kind: "dir" };
      throw Error("missing");
    });
    const resolver = grid([...lines], soft);
    const hits = [
      resolver.at(0, 2),
      resolver.at(lines.length - 1, lines[lines.length - 1].length - 1),
    ];
    expect(native.stat).not.toHaveBeenCalled();
    for (const hit of hits) {
      expect(hit?.segments).toHaveLength(lines.length);
      await openTerminalLink(hit, context, "space", local, native.editor);
      expect(native.reveal).toHaveBeenLastCalledWith(bundle);
    }
    expect(native.reveal).toHaveBeenCalledTimes(2);
    expect(native.editor).not.toHaveBeenCalled();
  },
);

it("opens a Windows file with spaces at its exact location", async () => {
  vi.clearAllMocks();
  native.stat.mockResolvedValue({ kind: "file" });
  const hit = grid(["C:\\Program Files\\Demo App\\log.txt:18:4"]).at(0, 23);
  await openTerminalLink(hit, context, "space", local, native.editor);
  expect(native.editor).toHaveBeenCalledExactlyOnceWith(
    "C:/Program Files/Demo App/log.txt",
    18,
    4,
  );
  expect(native.reveal).not.toHaveBeenCalled();
});

it("uses the current WSL distribution for a folder and reports a missing file URL", async () => {
  vi.clearAllMocks();
  const env = { kind: "wsl", distro: "Ubuntu" } as const;
  native.stat
    .mockResolvedValueOnce({ kind: "dir" })
    .mockRejectedValue(Error("missing"));
  const hit = grid(["`/home/me/My Folder`"]).at(0, 15);
  await openTerminalLink(hit, context, "space", env, native.editor);
  expect(native.stat).toHaveBeenCalledWith("/home/me/My Folder", env, true);
  expect(native.reveal).toHaveBeenCalledWith(
    "//wsl.localhost/Ubuntu/home/me/My Folder",
  );
  await openTerminalLink(
    grid(["file:///home/me/gone"]).at(0, 1),
    context,
    "space",
    env,
  );
  expect(native.inform).toHaveBeenCalledWith("Path not found", {
    description: "/home/me/gone",
  });
});

it("discards stale results before another lookup or action", async () => {
  vi.clearAllMocks();
  let current = true;
  native.stat.mockImplementation(async () => {
    current = false;
    return { kind: "symlink" };
  });
  await openTerminalLink(
    grid([bundle]).at(0, 1),
    { ...context, isCurrent: () => current },
    "space",
    local,
    native.editor,
  );
  expect(native.stat).toHaveBeenCalledOnce();
  expect(native.editor).not.toHaveBeenCalled();
  expect(native.inform).not.toHaveBeenCalled();
  expect(native.reveal).not.toHaveBeenCalled();
});

it("bounds missing path lookups and never reveals a prefix outside the click", async () => {
  vi.clearAllMocks();
  native.stat.mockImplementation(async (path) => {
    if (path.endsWith("/Agents")) return { kind: "dir" };
    throw Error("missing");
  });
  await openTerminalLink(
    grid([bundle]).at(0, 61),
    context,
    "space",
    local,
    native.editor,
  );
  expect(native.reveal).not.toHaveBeenCalled();
  expect(native.inform).toHaveBeenCalledOnce();
  native.stat.mockClear();
  const long = grid([`/tmp/missing${" word".repeat(900)}`]).at(0, 2);
  await openTerminalLink(long, context, "space", local, native.editor);
  expect(native.stat.mock.calls.length).toBeLessThanOrEqual(12);
  expect(native.inform).toHaveBeenCalledTimes(2);
});

it("resolves every hard split of a path with spaces, including within its extension", async () => {
  native.stat.mockImplementation(async (path) => {
    if (path === bundle) return { kind: "dir" };
    throw Error("missing");
  });
  for (let split = 1; split < bundle.length; split++) {
    native.reveal.mockClear();
    const lines = [
      bundle.slice(0, split).trimEnd(),
      `  ${bundle.slice(split).trimStart()}`,
    ];
    const hit = grid(lines).at(1, lines[1].length - 1);
    await openTerminalLink(hit, context, "space", local, native.editor);
    expect(native.reveal, `split at ${split}`).toHaveBeenCalledWith(bundle);
  }
});
