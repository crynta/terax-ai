import { commands } from "@/core/commands";
import { BranchPicker, lossOf } from "@/features/source-control/BranchPicker";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";

beforeAll(() => import("@/ui/AnchoredPopover"));

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const entry = (name: string, worktreePath: string | null = null) => ({
  name,
  kind: worktreePath ? "worktree" : "local",
  worktreePath,
  isHead: name === "main",
  isDetached: false,
});
const tree = (path: string, isMain: boolean) => ({
  path,
  branch: null,
  head: null,
  detached: false,
  bare: false,
  locked: false,
  lockReason: null,
  prunable: false,
  prunableReason: null,
  isMain,
  exists: true,
});
const report = {
  removed: false,
  path: "/trees/search",
  branch: "search",
  blockers: [],
  dirtyFiles: [],
  dirtyTotal: 0,
  untrackedCount: 0,
  unmergedCommits: 0,
  ignoredFiles: [],
  ignoredTotal: 0,
  ignoredRegenerable: 0,
  ignoredIdentical: 0,
  inconclusive: [],
  lockReason: null,
};

beforeEach(() => {
  vi.spyOn(commands, "gitListBranches").mockResolvedValue({
    branches: [
      entry("feature"),
      entry("main"),
      entry("old", "/repo-main"),
      entry("search", "/trees/search"),
    ],
  });
  vi.spyOn(commands, "gitWorktreeList").mockResolvedValue([
    tree("/repo-main", true),
    tree("/trees/search", false),
  ]);
});

async function open() {
  const onOpen = vi.fn();
  const ui = render(() => (
    <BranchPicker
      repo="/repo"
      env={null}
      branch="main"
      busy={false}
      mutate={(_, perform) => perform("/repo", null)}
      onOpen={onOpen}
    />
  ));
  fireEvent.click(ui.getByRole("button", { name: "Switch branch" }));
  flush();
  const field = await screen.findByRole("textbox");
  await screen.findByText("feature");
  await vi.waitFor(() => {
    flush();
    expect(
      screen.getByRole("button", { name: "Remove worktree search" }),
    ).toBeTruthy();
  });
  const type = (value: string) => {
    fireEvent.input(field, { target: { value } });
    flush();
  };
  return { field, onOpen, type };
}
const rows = () =>
  screen.getAllByRole("listitem").map((row) => row.textContent);

it("lists the current branch first and opens a worktree with Enter", async () => {
  const { field, onOpen, type } = await open();
  expect(rows()).toEqual([
    "main",
    "feature",
    "old/repo-main",
    "search/trees/search",
  ]);
  expect(screen.queryByRole("button", { name: "Remove worktree old" })).toBe(
    null,
  );
  type("trees");
  fireEvent.keyDown(field, { key: "Enter" });
  expect(onOpen).toHaveBeenCalledWith("/trees/search");
});

it("creates a branch, or a worktree with the files the project names", async () => {
  const create = vi
    .spyOn(commands, "gitBranchCreate")
    .mockResolvedValue({ name: "new-idea", commit: "1" });
  const checkout = vi
    .spyOn(commands, "gitCheckoutBranch")
    .mockResolvedValue(null);
  let ui = await open();
  ui.type("new idea");
  expect(rows()).toEqual(["New branch new-idea", "New worktree new-idea"]);
  fireEvent.keyDown(ui.field, { key: "Enter" });
  await vi.waitFor(() =>
    expect(checkout).toHaveBeenCalledWith("/repo", "new-idea", null),
  );
  expect(create).toHaveBeenCalledWith("/repo", "new-idea", null, null);
  cleanup();

  vi.spyOn(commands, "taskProjectConfig").mockResolvedValue({
    worktree: { include: [".env"] },
  } as Awaited<ReturnType<typeof commands.taskProjectConfig>>);
  const add = vi.spyOn(commands, "gitWorktreeAdd").mockResolvedValue({
    path: "/trees/new-idea",
    branch: "refs/heads/new-idea",
    head: "1",
    detached: false,
    copied: [],
    skipped: [],
    includeTruncated: false,
  });
  ui = await open();
  ui.type("new idea");
  fireEvent.keyDown(ui.field, { key: "ArrowDown" });
  flush();
  fireEvent.keyDown(ui.field, { key: "Enter" });
  await vi.waitFor(() =>
    expect(ui.onOpen).toHaveBeenCalledWith("/trees/new-idea"),
  );
  expect(add).toHaveBeenCalledWith(
    "/repo",
    {
      taskSlug: "new-idea",
      branch: { mode: "newBranch", name: "new-idea" },
      include: [".env"],
    },
    null,
  );
});

it("keeps a worktree that has work of its own and says what", async () => {
  const remove = vi
    .spyOn(commands, "gitWorktreeRemove")
    .mockResolvedValue({ ...report, removed: true });
  const preview = vi
    .spyOn(commands, "gitWorktreeRemovePreview")
    .mockResolvedValue({
      ...report,
      blockers: ["dirty", "unmerged"],
      dirtyTotal: 1,
      untrackedCount: 1,
      unmergedCommits: 1,
    });
  await open();
  const button = screen.getByRole("button", { name: "Remove worktree search" });
  fireEvent.click(button);
  expect(
    await screen.findByText("Kept: 2 changed files, 1 commit"),
  ).toBeTruthy();
  expect(preview).toHaveBeenCalledWith("/repo", "/trees/search", null, null);
  expect(remove).not.toHaveBeenCalled();

  const state = {
    head: "abc",
    fingerprint: "checked",
    options: { defaultRef: null, deleteBranch: false },
  };
  preview.mockResolvedValue({
    ...report,
    review: {
      state,
      safe: true,
      outcome: "preview",
      defaultBranch: { kind: "known", reference: "main", commit: "abc" },
      comparison: { divergence: null, merged: "yes", reason: "sameCommit" },
      losses: [],
      uniqueCommits: [],
      operations: [],
      submodules: [],
      nestedRepositories: [],
      branchDeleted: null,
      recoveryPath: null,
      metadataPath: null,
      recoveryRefPrefix: null,
      remainder: null,
    },
  });
  vi.mocked(commands.gitListBranches).mockResolvedValue({
    branches: [entry("main"), entry("search")],
  });
  fireEvent.click(button);
  await vi.waitFor(() => {
    flush();
    expect(remove).toHaveBeenCalledWith(
      "/repo",
      "/trees/search",
      { expected: state, accepted: [] },
      null,
    );
    expect(rows()).toEqual(["main", "search"]);
  });
});

it("never says a worktree is safe when a check did not finish", () => {
  expect(lossOf({ ...report, blockers: ["inconclusive"] })).toBe(
    "Kept: could not check everything",
  );
  expect(lossOf({ ...report, blockers: ["locked"] })).toBe("Locked");
});
