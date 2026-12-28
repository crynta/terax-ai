import { commands, type GitLogEntry } from "@/core/commands";
import { notifyRepositoryChanged } from "@/core/gitChanges";
import {
  RecentCommits,
  unpushed,
} from "@/features/source-control/RecentCommits";
import { MIN, NORMAL, settle } from "@/features/source-control/section";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const commit = (n: number, patch: Partial<GitLogEntry> = {}): GitLogEntry => ({
  sha: `c${n}`,
  shortSha: `c${n}`,
  author: "Ada",
  authorEmail: "ada@example.com",
  timestampSecs: Date.now() / 1000 - n * 3600,
  parents: [`c${n + 1}`],
  subject: `Commit ${n}`,
  filesChanged: 1,
  insertions: 1,
  deletions: 0,
  ...patch,
});

beforeEach(() => {
  localStorage.clear();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function show(ahead = 0) {
  const onOpen = vi.fn();
  render(() => (
    <RecentCommits
      repo="/repo"
      env={null}
      version="1"
      ahead={ahead}
      upstream="origin/main"
      spare={() => 300}
      onOpen={onOpen}
      onHistory={() => {}}
    />
  ));
  flush();
  return { onOpen };
}

it("says which commits only exist here when the line is straight", () => {
  const line = [1, 2, 3].map((n) => commit(n));
  expect(unpushed(line, 2)).toBe(2);
  expect(unpushed(line, 0)).toBe(0);
  const merge = commit(1, { parents: ["c2", "x"] });
  expect(unpushed([merge, commit(2)], 2)).toBe(0);
  expect(unpushed([commit(1, { parents: ["c9"] }), commit(2)], 1)).toBe(0);
});

it("lists the newest commits and opens a file of one", async () => {
  vi.spyOn(commands, "gitLog").mockResolvedValue([commit(1), commit(2)]);
  vi.spyOn(commands, "gitHistoryRemoteWeb").mockResolvedValue(null);
  vi.spyOn(commands, "gitCommitFiles").mockResolvedValue([
    {
      path: "src/a.ts",
      originalPath: null,
      status: "M",
      statusLabel: "Modified",
      added: 1,
      removed: 0,
      isBinary: false,
    },
  ]);
  const { onOpen } = show(1);
  const first = await screen.findByRole("button", {
    name: /Commit 1.*not pushed yet.*1h/,
  });
  expect(screen.getByRole("button", { name: /Commit 2/ }).textContent).toBe(
    "Commit 22h",
  );
  fireEvent.keyDown(first, { key: "ArrowDown" });
  expect(document.activeElement?.textContent).toContain("Commit 2");
  fireEvent.click(first);
  fireEvent.click(await screen.findByRole("button", { name: /a\.ts/ }));
  expect(onOpen).toHaveBeenCalledWith(
    expect.objectContaining({
      kind: "gitCommitFile",
      sha: "c1",
      path: "src/a.ts",
    }),
  );
});

it("reads again after a change and takes no room without a commit", async () => {
  const log = vi
    .spyOn(commands, "gitLog")
    .mockRejectedValueOnce("no commits yet")
    .mockResolvedValue([commit(1)]);
  show();
  await vi.waitFor(() => expect(log).toHaveBeenCalledOnce());
  expect(screen.queryByRole("region", { name: "Commits" })).toBeNull();
  notifyRepositoryChanged("/other", null);
  expect(log).toHaveBeenCalledOnce();
  notifyRepositoryChanged("/repo", null);
  expect(await screen.findByRole("region", { name: "Commits" })).toBeDefined();
});

it("keeps a height that fits and folds when it is dragged shut", () => {
  expect(settle(250.4, 400)).toBe(250);
  expect(settle(900, 400)).toBe(400);
  expect(settle(MIN - 10, 400)).toBe(MIN);
  expect(settle(MIN / 2 - 1, 400)).toBeUndefined();
  expect(settle(300, 10)).toBe(MIN);
});

it("draws the line where the other side ends", async () => {
  vi.spyOn(commands, "gitLog").mockResolvedValue(
    [1, 2, 3].map((n) => commit(n)),
  );
  show(2);
  const mark = await screen.findByText("origin/main");
  expect(mark.closest("li")?.textContent).toContain("Commit 3");
});

it("takes its height from a drag or the keys and remembers it", async () => {
  vi.spyOn(commands, "gitLog").mockResolvedValue([commit(1)]);
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(
    function (this: HTMLElement) {
      return this.className === "commits"
        ? Number.parseFloat(this.style.getPropertyValue("--height"))
        : 0;
    },
  );
  show();
  const edge = await screen.findByRole("separator");
  const now = () => Number(edge.getAttribute("aria-valuenow"));
  const saved = () => localStorage.getItem("terax.git.commits-height");
  expect(now()).toBe(NORMAL);

  fireEvent.pointerDown(edge, { button: 0, pointerId: 1, clientY: 500 });
  fireEvent.pointerMove(window, { pointerId: 1, clientY: 450 });
  flush();
  expect(now()).toBe(NORMAL + 50);
  expect(saved()).toBeNull();
  fireEvent.pointerUp(window, { pointerId: 1, clientY: 450 });
  flush();
  expect(saved()).toBe(String(NORMAL + 50));
  fireEvent.pointerMove(window, { pointerId: 1, clientY: 300 });
  flush();
  expect(now()).toBe(NORMAL + 50);

  fireEvent.pointerDown(edge, { button: 0, pointerId: 1, clientY: 500 });
  fireEvent.pointerMove(window, { pointerId: 1, clientY: 900 });
  flush();
  expect(screen.queryByRole("list")).toBeNull();
  fireEvent.keyDown(window, { key: "Escape" });
  flush();
  expect(now()).toBe(NORMAL + 50);

  fireEvent.keyDown(edge, { key: "End" });
  flush();
  expect(now()).toBe(NORMAL + 350);
  fireEvent.keyDown(edge, { key: "Enter" });
  flush();
  expect(now()).toBe(0);
  expect(localStorage.getItem("terax.git.commits-closed")).toBe("1");
  fireEvent.keyDown(edge, { key: "Enter" });
  flush();
  expect(now()).toBe(NORMAL + 350);
  fireEvent.dblClick(edge);
  flush();
  expect(now()).toBe(NORMAL);
  expect(saved()).toBe(String(NORMAL));
});
