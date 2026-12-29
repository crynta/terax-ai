import { scopeSentence } from "@/features/review/lib/words";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ReviewFile } from "../lib/files";
import type { Patch } from "../lib/rows";
import type { ReviewTarget } from "../open";
import ReviewCard, { type PaneAgent } from "../ReviewCard";
import { file, patch } from "./data";

const native = vi.hoisted(() => ({
  gitResolveRepo: vi.fn(),
  gitWatch: vi.fn(),
  gitUnwatch: vi.fn(),
  reviewPage: vi.fn(),
  reviewFiles: vi.fn(),
  reviewLines: vi.fn(),
  reviewUndo: vi.fn(),
  reviewRestore: vi.fn(),
  reviewRestorePreview: vi.fn(),
  reviewMarkReviewed: vi.fn(),
  orchSend: vi.fn(),
}));
const host = vi.hoisted(() => ({
  changed: (_: unknown) => {},
  toast: Object.assign(vi.fn(), { error: vi.fn() }),
  copy: vi.fn(),
}));
vi.mock("@/core/commands", () => ({ commands: native }));
vi.mock("@/core/state", () => ({ useTopic: () => ({}) }));
vi.mock("@/core/textClipboard", () => ({ writeClipboardText: host.copy }));
vi.mock("@/ui/toast", () => ({ toast: host.toast }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => false }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (_: string, heard: (event: unknown) => void) => {
    host.changed = heard;
    return () => {};
  },
}));

let roots = 0;
let root = "";
let shown: { to: string; files: ReviewFile[]; patches: Patch[] };
let turns: Record<string, unknown>[];

const turn = (id: number, extra = {}) => ({
  id,
  agent: "claude",
  name: null,
  startedAt: 1_000 * id,
  endedAt: 1_000 * id + 500,
  running: false,
  openEnded: false,
  files: 1,
  others: [],
  ...extra,
});
const write = (to: string, ...patches: Patch[]) => {
  shown = {
    to,
    patches,
    files: patches.map((p) => file(p.path, { after: to + p.path })),
  };
};
const edited = () =>
  host.changed({ payload: { repo: root, kinds: ["worktree"] } });

beforeEach(() => {
  localStorage.clear();
  root = `/work/${++roots}`;
  turns = [turn(1), turn(2)];
  write("t1", patch("src/a.ts", [1, 1, " one", "+two"]));
  vi.clearAllMocks();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(900);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1200);
  native.gitResolveRepo.mockImplementation(async () => ({ repoRoot: root }));
  native.gitWatch.mockImplementation(async () => ({
    watching: true,
    repo: root,
  }));
  native.gitUnwatch.mockResolvedValue(null);
  native.reviewPage.mockImplementation(async (_: string, asked) => {
    const last = turns.at(-1);
    const latest = last ? { kind: "turn", id: last.id } : { kind: "new" };
    const scope = asked.kind === "latest" ? latest : asked;
    return {
      root,
      scope,
      branch: "main",
      from: "t0",
      to: shown.to,
      live: scope.kind !== "turn" || turns.at(-1)?.running,
      base: null,
      since: null,
      reviewedAt: null,
      reviewedOn: null,
      files: shown.files,
      truncated: false,
      leftOut: [],
      turns: { turns, working: [], gaveUp: null },
    };
  });
  native.reviewFiles.mockImplementation(async (_r, _f, _t, files) =>
    files.flatMap(({ path }: { path: string }) =>
      shown.patches.filter((p) => p.path === path),
    ),
  );
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function card(extra: Partial<ReviewTarget> = {}, pane?: PaneAgent) {
  const calls = { onLeave: vi.fn(), onClose: vi.fn(), onOpenFile: vi.fn() };
  const [target, setTarget] = createSignal<ReviewTarget>({
    folder: root,
    follow: false,
    focus: true,
    ...extra,
  });
  render(() => (
    <ReviewCard
      target={target()}
      env={null}
      pane={pane}
      shortcut="R"
      onLayout={() => {}}
      onError={(error) => {
        throw error;
      }}
      {...calls}
    />
  ));
  return { ...calls, setTarget };
}
const list = () => screen.findByRole("region", { name: "Changed files" });
const press = async (key: string) => {
  fireEvent.keyDown(await list(), { key });
  flush();
};
const lastScope = () => native.reviewPage.mock.calls.at(-1)?.[1];

it("opens on the last turn and shows its lines", async () => {
  card();
  await list();
  await screen.findByText("two");
  expect(native.reviewPage).toHaveBeenCalledTimes(1);
  expect(lastScope()).toEqual({ kind: "latest" });
  expect(screen.getByTitle(/while Claude worked/)).toBeTruthy();
});

it("shows everything new where there are no turns", async () => {
  turns = [];
  card();
  await screen.findByText("two");
  expect(screen.getByTitle("Everything since the last commit.")).toBeTruthy();
});

it("follows the newest change, and leaves the view alone once paused", async () => {
  turns = [turn(3, { running: true, endedAt: null })];
  card({ follow: true });
  await screen.findByText("two");
  write(
    "t2",
    patch("src/a.ts", [1, 1, " one", "+two"]),
    patch("src/b.ts", [1, 1, "+three"]),
  );
  edited();
  await screen.findByText("three");
  expect(screen.queryByText(/New change in/)).toBeNull();

  await press("k");
  await screen.findByText("Follow is paused");
  write("t3", patch("src/c.ts", [1, 1, "+four"]));
  edited();
  await screen.findByText("New change in c.ts");
  fireEvent.click(screen.getByText("Show"));
  await waitFor(() => expect(screen.queryByText("Show")).toBeNull());
  expect(
    screen.getByRole("button", { name: "Follow" }).getAttribute("aria-pressed"),
  ).toBe("true");
});

it("keeps the last good view while a file changes under the read", async () => {
  card();
  await screen.findByText("two");
  native.reviewPage.mockRejectedValueOnce({ kind: "failed", message: "gone" });
  write("t2", patch("src/a.ts", [1, 1, " one", "+five"]));
  edited();
  await waitFor(() => expect(native.reviewPage).toHaveBeenCalledTimes(2), {
    timeout: 2_000,
  });
  expect(screen.getByText("two")).toBeTruthy();
  expect(screen.queryByText("gone")).toBeNull();
  await screen.findByText("five", {}, { timeout: 2_000 });
});

it("says plainly why there is nothing to compare", async () => {
  native.reviewPage.mockRejectedValue({ kind: "notGit" });
  card();
  await screen.findByText("This folder is not in Git");
  expect(screen.queryByText("Uncommitted")).toBeNull();
});

it("folds a viewed file until it changes again", async () => {
  card();
  await screen.findByText("two");
  await press("v");
  await waitFor(() => expect(screen.queryByText("two")).toBeNull());
  expect(screen.getByText(/1 of 1 viewed/)).toBeTruthy();
  edited();
  await waitFor(() => expect(native.reviewPage).toHaveBeenCalledTimes(2), {
    timeout: 2_000,
  });
  expect(screen.queryByText("two")).toBeNull();
  write("t2", patch("src/a.ts", [1, 1, " one", "+six"]));
  edited();
  await screen.findByText("six", {}, { timeout: 2_000 });
});

async function comment(text: string) {
  await screen.findByText("two");
  await press("c");
  const box = await screen.findByRole("textbox", { name: "Comment on line 2" });
  fireEvent.input(box, { target: { value: text } });
  flush();
  fireEvent.keyDown(box, { key: "Enter" });
  await screen.findByText("1 comment");
}
const message = `A review comment on your changes:

src/a.ts, line 2
> two

Use three.`;

it("puts comments in the prompt of a terminal agent without sending", async () => {
  const paste = vi.fn(() => true);
  const { onLeave } = card({}, { name: "Claude", asking: false, paste });
  await comment("Use three.");
  fireEvent.click(screen.getByText("Put in Claude's prompt"));
  await waitFor(() => expect(paste).toHaveBeenCalledWith(message));
  expect(onLeave).toHaveBeenCalled();
  await waitFor(() => expect(screen.queryByText("1 comment")).toBeNull());
});

it("keeps comments while the agent asks something or cannot take text", async () => {
  const paste = vi.fn(() => false);
  card({}, { name: "Claude", asking: true, paste });
  await comment("Use three.");
  fireEvent.click(screen.getByText("Put in Claude's prompt"));
  await waitFor(() => expect(host.toast).toHaveBeenCalled());
  expect(paste).not.toHaveBeenCalled();
  expect(screen.getByText("1 comment")).toBeTruthy();
});

it("sends comments to a worker, and keeps them when that fails", async () => {
  native.orchSend.mockResolvedValueOnce({ delivery: "failed" });
  card({ agent: { key: "w1", name: "Run tests" } });
  await comment("Use three.");
  fireEvent.click(screen.getByText("Send to Run tests"));
  await waitFor(() => expect(host.toast.error).toHaveBeenCalled());
  expect(screen.getByText("1 comment")).toBeTruthy();
  native.orchSend.mockResolvedValueOnce({ delivery: "queued" });
  await waitFor(() =>
    expect(
      screen.getByText("Send to Run tests").closest("button")?.disabled,
    ).toBe(false),
  );
  fireEvent.click(screen.getByText("Send to Run tests"));
  await waitFor(() => expect(screen.queryByText("1 comment")).toBeNull());
  expect(native.orchSend).toHaveBeenLastCalledWith("w1", message, false);
});

it("copies comments when there is no agent, and finds them after a restart", async () => {
  card();
  await comment("Use three.");
  fireEvent.click(screen.getByText("Copy as prompt"));
  await waitFor(() => expect(host.copy).toHaveBeenCalledWith(message));
  cleanup();
  card();
  await screen.findByText("1 comment");
});

it("undoes exactly what is on screen and reports a refusal", async () => {
  native.reviewUndo.mockResolvedValue({
    done: false,
    refusal: { kind: "changed", paths: ["src/a.ts"] },
    paths: [],
    skipped: [],
    undo: null,
    stagedKept: false,
  });
  card();
  await screen.findByText("two");
  fireEvent.click(screen.getByText("Undo"));
  await waitFor(() =>
    expect(native.reviewUndo).toHaveBeenCalledWith(root, {
      from: "t0",
      to: "t1",
      path: "src/a.ts",
      oldPath: null,
      hunk: shown.patches[0].hunks[0].id,
    }),
  );
  await waitFor(() =>
    expect(host.toast).toHaveBeenCalledWith(
      "Nothing was undone",
      expect.objectContaining({
        description: "Changed since you looked: src/a.ts. Nothing was undone.",
      }),
    ),
  );
});

it("lists what going back changes, and only then goes back", async () => {
  native.reviewRestorePreview.mockResolvedValue({
    tree: "expected",
    changes: [{ path: "src/new.ts", status: "deleted" }],
    total: 1,
    skipped: [],
    headMoved: false,
    refusal: null,
  });
  native.reviewRestore.mockResolvedValue({
    done: true,
    refusal: null,
    paths: ["src/new.ts"],
    skipped: [],
    undo: 9,
    stagedKept: false,
  });
  card();
  await screen.findByText("two");
  fireEvent.click(screen.getByText("Go back to before this turn…"));
  await screen.findByText("src/new.ts", {}, { timeout: 3_000 });
  expect(screen.getByText("goes away")).toBeTruthy();
  expect(native.reviewRestore).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Go back" }));
  await waitFor(() =>
    expect(native.reviewRestore).toHaveBeenCalledWith(
      root,
      { kind: "beforeTurn", id: 2 },
      "expected",
    ),
  );
});

it("gives the keyboard back on Escape and stops watching when it closes", async () => {
  const { onLeave, onClose } = card();
  await screen.findByText("two");
  await press("Escape");
  expect(onLeave).toHaveBeenCalled();
  expect(onClose).not.toHaveBeenCalled();
  cleanup();
  await waitFor(() => expect(native.gitUnwatch).toHaveBeenCalledWith(root));
});

it("folds everything, and shows it again", async () => {
  write(
    "t1",
    patch("src/a.ts", [1, 1, "+two"]),
    patch("web/b.ts", [1, 1, "+six"]),
  );
  card();
  await screen.findByText("two");
  fireEvent.click(screen.getByRole("button", { name: "Collapse all" }));
  await waitFor(() => expect(screen.queryByText("two")).toBeNull());
  expect(screen.getByTitle("src")).toBeTruthy();
  expect(screen.getByTitle("web/b.ts")).toBeTruthy();
  fireEvent.click(screen.getByTitle("web"));
  await waitFor(() => expect(screen.queryByTitle("web/b.ts")).toBeNull());
  fireEvent.click(screen.getByRole("button", { name: "Expand all" }));
  await screen.findByText("two");
  expect(screen.getByText("six")).toBeTruthy();
});

it("shows one kind of file, but never marks the hidden ones reviewed", async () => {
  write(
    "t1",
    patch("src/a.ts", [1, 1, "+two"]),
    patch("src/a.test.ts", [1, 1, "+six"]),
  );
  card();
  await screen.findByText("two");
  fireEvent.click(screen.getByRole("button", { name: "New" }));
  await screen.findByRole("button", { name: "Mark reviewed" });
  fireEvent.click(screen.getByRole("button", { name: /^Tests/ }));
  await waitFor(() => expect(screen.queryByText("two")).toBeNull());
  expect(screen.getByText("six")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Mark reviewed" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Show all" }));
  await screen.findByText("two");
});

it("reads the patches again without changes in spacing", async () => {
  card();
  await screen.findByText("two");
  expect(native.reviewFiles.mock.lastCall?.[4]).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "More" }));
  fireEvent.click(
    await screen.findByRole("menuitemcheckbox", {
      name: "Hide spacing changes",
    }),
  );
  await waitFor(() =>
    expect(native.reviewFiles.mock.lastCall?.[4]).toBe(false),
  );
});

it("shows the unchanged lines above a change", async () => {
  write("t1", patch("src/a.ts", [3, 3, " one", "+two"]));
  native.reviewLines.mockResolvedValue(["first", "second"]);
  card();
  await screen.findByText("two");
  fireEvent.click(
    screen.getByRole("button", { name: "Show 2 unchanged lines" }),
  );
  await screen.findByText("first");
  expect(native.reviewLines).toHaveBeenCalledWith(root, "t1src/a.ts", 1, 2);
  expect(screen.queryByRole("button", { name: /unchanged/ })).toBeNull();
});

it("offers the branch where nothing is new", async () => {
  turns = [];
  shown.files = [];
  const page = native.reviewPage.getMockImplementation();
  native.reviewPage.mockImplementation(async (...args: unknown[]) => ({
    ...(await page?.(...args)),
    base: "origin/main",
  }));
  card();
  fireEvent.click(
    await screen.findByRole("button", { name: "Show this branch" }),
  );
  await vi.waitFor(() => expect(lastScope()).toEqual({ kind: "branch" }));
});

it("says where new begins before anything was marked reviewed", () => {
  const page = { since: Date.now() - 36e5, reviewedAt: null };
  expect(scopeSentence({ kind: "new" }, page as never, undefined)).toMatch(
    /^Everything since the first turn here, /,
  );
});

it("folds and unfolds files and folders with the arrows", async () => {
  write(
    "t1",
    patch("src/a.ts", [3, 3, " one", "+two"]),
    patch("web/b.ts", [1, 1, "+six"]),
  );
  native.reviewLines.mockResolvedValue(["first", "second"]);
  card();
  await screen.findByText("two");
  const current = () => document.querySelector(".rv-list [data-current]");
  await press("j");
  await press("ArrowRight");
  await screen.findByText("first");
  // From a change to its file, then to its folder, one step at a time.
  await press("ArrowLeft");
  expect(current()?.textContent).toContain("a.ts");
  await press("ArrowLeft");
  await waitFor(() => expect(screen.queryByText("two")).toBeNull());
  await press("ArrowLeft");
  expect(current()?.className).toBe("rv-folder");
  await press("ArrowLeft");
  await waitFor(() => expect(screen.queryByTitle("src/a.ts")).toBeNull());
  // A folder has no changes of its own to undo.
  await press("u");
  expect(native.reviewUndo).not.toHaveBeenCalled();
  await press("ArrowRight");
  await screen.findByTitle("src/a.ts");
});

it("undoes the change the keyboard is on", async () => {
  native.reviewUndo.mockResolvedValue({
    done: true,
    refusal: null,
    paths: ["src/a.ts"],
    skipped: [],
    undo: 1,
    stagedKept: false,
  });
  card();
  await screen.findByText("two");
  await press("j");
  await press("u");
  await waitFor(() =>
    expect(native.reviewUndo).toHaveBeenCalledWith(
      root,
      expect.objectContaining({
        path: "src/a.ts",
        hunk: shown.patches[0].hunks[0].id,
      }),
    ),
  );
});
