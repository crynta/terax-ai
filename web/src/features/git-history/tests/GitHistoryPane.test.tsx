import type {
  GitHistoryCursor,
  GitHistoryPage_Serialize,
  GitLogEntry,
} from "@/core/commands";
import type { PaneCapabilities } from "@/features/panes/paneRuntime";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { GitHistoryPane } from "../GitHistoryPane";

const commands = vi.hoisted(() => ({
  gitHistoryPage: vi.fn(),
  gitHistoryRemoteWeb: vi.fn(),
  gitCommitFiles: vi.fn(),
  gitWatch: vi.fn(),
  gitUnwatch: vi.fn(),
}));
const events = vi.hoisted(() => ({ listen: vi.fn() }));
const external = vi.hoisted(() => ({ openUrl: vi.fn() }));
vi.mock("@/core/commands", () => ({ commands }));
vi.mock("@tauri-apps/api/event", () => events);
vi.mock("@tauri-apps/plugin-opener", () => external);

const cursor: GitHistoryCursor = {
  head: "head",
  offset: 30,
  graph: { lanes: ["next"], maxLaneCount: 1 },
};
const commit = (index: number): GitLogEntry => ({
  sha: `sha-${index}`,
  shortSha: `hash${index}`,
  author: "Author",
  authorEmail: "author@example.com",
  timestampSecs: 1_701_200_000,
  parents: [],
  subject: `Commit subject ${index}`,
  filesChanged: 1,
  insertions: 1,
  deletions: 1,
});
const page = (
  commits: GitLogEntry[],
  nextCursor: GitHistoryCursor | null = null,
): GitHistoryPage_Serialize => ({
  commits,
  rows: commits.map(({ sha }) => ({
    sha,
    lane: 0,
    nodeColor: "#60a5fa",
    laneCount: 1,
    topEdges: [],
    bottomEdges: [],
  })),
  railWidth: 22,
  nextCursor,
});

beforeEach(() => {
  vi.resetAllMocks();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(128);
  events.listen.mockResolvedValue(vi.fn());
  commands.gitHistoryRemoteWeb.mockResolvedValue(null);
  commands.gitWatch.mockResolvedValue({
    watching: true,
    repo: "watch",
    truncated: false,
  });
  commands.gitUnwatch.mockResolvedValue(null);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("windows the graph and retries the Rust cursor as the list reaches the next page", async () => {
  commands.gitHistoryPage
    .mockResolvedValueOnce(
      page(
        Array.from({ length: 30 }, (_, index) => commit(index)),
        cursor,
      ),
    )
    .mockRejectedValueOnce("Could not read next page")
    .mockResolvedValueOnce(page([commit(30)]));
  const view = render(() => (
    <GitHistoryPane
      repoRoot="/repo"
      workspace={null}
      active
      onOpenFile={vi.fn()}
    />
  ));
  const first = (await view.findByText("Commit subject 0")).closest("button");
  expect(first?.querySelector("circle")?.getAttribute("fill")).toBe("#60a5fa");
  expect(view.queryByText("Commit subject 29")).toBeNull();
  expect(commands.gitHistoryPage).toHaveBeenCalledTimes(1);
  expect(commands.gitHistoryPage).toHaveBeenNthCalledWith(
    1,
    "/repo",
    30,
    null,
    null,
  );

  const viewport = view.getByLabelText("Git commits");
  viewport.scrollTop = 850;
  fireEvent.scroll(viewport);
  expect(await view.findByText("Could not read next page")).toBeTruthy();
  fireEvent.click(view.getByRole("button", { name: "Retry" }));
  expect(await view.findByText("Commit subject 30")).toBeTruthy();
  expect(view.getByText("End of history")).toBeTruthy();
  expect(commands.gitHistoryPage.mock.calls.slice(1)).toEqual([
    ["/repo", 30, cursor, null],
    ["/repo", 30, cursor, null],
  ]);
});

it("filters from the shell and opens a selected commit's file with its original path", async () => {
  commands.gitHistoryPage.mockResolvedValue(page([commit(1), commit(2)]));
  commands.gitHistoryRemoteWeb.mockResolvedValue({
    host: "gitlab",
    baseUrl: "https://gitlab.com/group/project",
  });
  commands.gitCommitFiles
    .mockRejectedValueOnce("Unable to list files")
    .mockResolvedValueOnce([
      {
        path: "src/next.ts",
        originalPath: "src/old.ts",
        status: "R",
        statusLabel: "Renamed",
        added: 1,
        removed: 2,
        isBinary: false,
      },
    ]);
  external.openUrl.mockResolvedValue(null);
  const openFile = vi.fn();
  let search: PaneCapabilities["git-history"]["search"];
  const view = render(() => (
    <GitHistoryPane
      repoRoot="/repo"
      workspace={null}
      active
      onOpenFile={openFile}
      registerCapabilities={(capabilities) => {
        search = capabilities.search;
        return () => {
          search = undefined;
        };
      }}
    />
  ));
  await view.findByText("Commit subject 1");
  search?.setQuery(" subject 2 ");
  flush();
  expect(search?.matches?.()).toEqual({
    query: " subject 2 ",
    current: 0,
    total: 1,
  });
  expect(view.queryByText("Commit subject 1")).toBeNull();
  fireEvent.click(view.getByRole("button", { name: /Commit subject 2/ }));
  expect(
    await screen.findByRole("dialog", { name: "Commit details" }),
  ).toBeTruthy();
  expect(await screen.findByText("Unable to list files")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  const file = await screen.findByRole("button", { name: /next.ts/ });
  expect(commands.gitCommitFiles.mock.calls).toEqual([
    ["/repo", "sha-2", null],
    ["/repo", "sha-2", null],
  ]);
  fireEvent.click(screen.getByRole("button", { name: "View on GitLab" }));
  expect(external.openUrl).toHaveBeenCalledWith(
    "https://gitlab.com/group/project/-/commit/sha-2",
  );
  fireEvent.click(file);
  flush();
  expect(openFile).toHaveBeenCalledWith({
    kind: "gitCommitFile",
    repoRoot: "/repo",
    sha: "sha-2",
    shortSha: "hash2",
    subject: "Commit subject 2",
    path: "src/next.ts",
    originalPath: "src/old.ts",
  });
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("ignores an earlier repository response and refreshes watched HEAD changes", async () => {
  let finishFirst!: (result: GitHistoryPage_Serialize) => void;
  commands.gitHistoryPage
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishFirst = resolve;
        }),
    )
    .mockResolvedValueOnce(page([commit(20)]))
    .mockResolvedValueOnce(page([commit(21)]));
  const [repo, setRepo] = createSignal("/old");
  const view = render(() => (
    <GitHistoryPane
      repoRoot={repo()}
      workspace={null}
      active
      onOpenFile={vi.fn()}
    />
  ));
  await waitFor(() =>
    expect(commands.gitHistoryPage).toHaveBeenCalledWith(
      "/old",
      30,
      null,
      null,
    ),
  );

  setRepo("/new");
  flush();
  expect(await view.findByText("Commit subject 20")).toBeTruthy();
  finishFirst(page([commit(19)]));
  await Promise.resolve();
  flush();
  expect(view.queryByText("Commit subject 19")).toBeNull();

  const event = events.listen.mock.lastCall?.[1];
  event({ payload: { repo: "watch", kinds: ["worktree"] } });
  expect(commands.gitHistoryPage).toHaveBeenCalledTimes(2);
  event({ payload: { repo: "watch", kinds: ["head"] } });
  expect(await view.findByText("Commit subject 21")).toBeTruthy();
  expect(commands.gitHistoryPage).toHaveBeenLastCalledWith(
    "/new",
    30,
    null,
    null,
  );
});

it("says how far a search reached and continues it in older commits", async () => {
  commands.gitHistoryPage
    .mockResolvedValueOnce(
      page(
        Array.from({ length: 30 }, (_, index) => commit(index)),
        cursor,
      ),
    )
    .mockResolvedValueOnce(page([commit(99)]));
  let search: PaneCapabilities["git-history"]["search"];
  const view = render(() => (
    <GitHistoryPane
      repoRoot="/repo"
      workspace={null}
      active
      onOpenFile={vi.fn()}
      registerCapabilities={(capabilities) => {
        search = capabilities.search;
        return () => {};
      }}
    />
  ));
  await view.findByText("Commit subject 1");
  search?.setQuery("subject 99");
  flush();
  expect(
    await view.findByText(/No match in\s+the last\s+30\s+commits/),
  ).toBeTruthy();
  fireEvent.click(view.getByRole("button", { name: "Search older" }));
  expect(await view.findByRole("button", { name: /subject 99/ })).toBeTruthy();
  search?.setQuery("nothing");
  flush();
  expect(view.getByText("No commits match")).toBeTruthy();
});

it("is one stop for Tab and moves through the commits with the arrows", async () => {
  commands.gitHistoryPage.mockResolvedValue(
    page(Array.from({ length: 12 }, (_, index) => commit(index))),
  );
  const view = render(() => (
    <GitHistoryPane
      repoRoot="/repo"
      workspace={null}
      active
      onOpenFile={vi.fn()}
    />
  ));
  const row = async (index: number) =>
    (await view.findByText(`Commit subject ${index}`)).closest("button");
  const tabStops = () => view.container.querySelectorAll('[tabindex="0"]');
  (await row(0))?.focus();
  expect(tabStops()).toHaveLength(1);
  for (const [key, index] of [
    ["ArrowDown", 1],
    ["ArrowDown", 2],
    ["ArrowUp", 1],
    ["Home", 0],
    ["ArrowUp", 0],
  ] as const) {
    fireEvent.keyDown(document.activeElement as Element, { key });
    flush();
    await new Promise((resolve) => requestAnimationFrame(resolve));
    expect(document.activeElement).toBe(await row(index));
    expect(tabStops()).toHaveLength(1);
  }
});
