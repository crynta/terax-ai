import {
  commands,
  type GitChangedFile_Serialize,
  type GitFileDiff_Serialize,
  type ScmSummary_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { onFileRefresh, onRepositoryChanged } from "@/core/gitChanges";
import { GitHistoryPane } from "@/features/git-history";
import { SourceControlPanel } from "@/features/source-control/SourceControlPanel";
import { readTerminalClipboard } from "@/features/terminal/lib/terminalClipboard";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { createSignal, createStore, flush, untrack } from "solid-js";
import { afterEach, beforeEach, expect, it, onTestFinished, vi } from "vitest";

const { topic } = vi.hoisted(() => ({ topic: vi.fn() }));
const writeText = vi.hoisted(() => vi.fn(async (_text: string) => {}));
const events = vi.hoisted(() => ({ listen: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => events);
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText }));
vi.mock("@tauri-apps/plugin-opener", () => ({
  revealItemInDir: vi.fn(async () => undefined),
}));
vi.mock("@/core/state", () => ({
  useTopic: topic,
  useStateStreamToken: () => () => "session",
}));

const summary: ScmSummary_Serialize = {
  repoRoot: "/repo",
  branch: "main",
  upstream: "origin/main",
  ahead: 0,
  behind: 0,
  isDetached: false,
  isLoading: false,
  truncated: false,
  changedCount: 1,
  added: 1,
  removed: 0,
  stagedCount: 0,
  unstagedCount: 1,
  localError: null,
  lastRemoteError: null,
};
const file: GitChangedFile_Serialize = {
  path: "src/file.ts",
  originalPath: null,
  indexStatus: " ",
  worktreeStatus: "M",
  staged: false,
  unstaged: true,
  untracked: false,
  statusLabel: "Modified",
};
const topics = {
  repoId: "1",
  repoRoot: summary.repoRoot,
  summaryTopic: "scm.summary.1",
  filesTopic: "scm.files.1",
};
const diff: GitFileDiff_Serialize = {
  path: file.path,
  oldPath: null,
  status: "modified",
  unchanged: false,
  binary: false,
  submodule: false,
  symlink: false,
  added: 1,
  removed: 0,
  hunks: [
    {
      id: "hunk-id",
      header: "@@ -1 +1,2 @@",
      oldStart: 1,
      oldLines: 1,
      newStart: 1,
      newLines: 2,
      lines: [
        {
          kind: "add",
          text: "changed",
          oldLine: null,
          newLine: 2,
          noNewline: false,
        },
      ],
      added: 1,
      removed: 0,
    },
  ],
  fingerprint: "diff-fingerprint",
  truncated: false,
  contents: null,
  contentsOmitted: "disabled",
  from: { kind: "index" },
  to: { kind: "worktree" },
};

beforeEach(() => {
  events.listen.mockReset().mockResolvedValue(vi.fn());
  vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(160);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function panel(
  next: Partial<ScmSummary_Serialize> = {},
  currentFile = file,
  workspace: WorkspaceEnv | null = null,
  generateCommitMessage?: (
    repo: string,
    workspace: WorkspaceEnv | null,
  ) => Promise<string>,
) {
  const [model, setModel] = createStore({
    summary: { value: { ...summary, ...next } },
    files: { value: { [currentFile.path]: currentFile } },
  });
  topic.mockImplementation((name) =>
    untrack(() => (name === topics.summaryTopic ? model.summary : model.files)),
  );
  const openDiff = vi.fn();
  const openFile = vi.fn();
  const [visible, setVisible] = createSignal(true);
  const [repo, setRepo] = createSignal<typeof topics>();
  setRepo(topics);
  flush();
  const ui = render(() => (
    <SourceControlPanel
      topics={repo()}
      visible={visible()}
      workspace={workspace}
      onOpenFile={openFile}
      onOpenDiff={openDiff}
      generateCommitMessage={generateCommitMessage}
    />
  ));
  flush();
  return { ...ui, openDiff, openFile, setModel, setVisible, setRepo };
}

async function choose(ui: ReturnType<typeof panel>, name: string) {
  fireEvent.click(ui.getByRole("button", { name: "Git actions" }));
  flush();
  const role = name.startsWith("Amend") ? "menuitemcheckbox" : "menuitem";
  fireEvent.click(await screen.findByRole(role, { name }));
  flush();
}

async function settle() {
  await Promise.resolve();
  await Promise.resolve();
  flush();
}

it("uses topic changes to update rows and opens the matching staged or unstaged diff", async () => {
  const stage = vi.spyOn(commands, "gitStage").mockResolvedValue(null);
  const unstage = vi
    .spyOn(commands, "gitUnstage")
    .mockRejectedValue("index locked");
  const ui = panel();
  fireEvent.click(
    ui.getByRole("button", { name: "Open diff for src/file.ts" }),
  );
  expect(ui.openDiff).toHaveBeenLastCalledWith(
    expect.objectContaining({ mode: "-", path: file.path }),
  );
  fireEvent.click(ui.getByRole("checkbox", { name: "Stage src/file.ts" }));
  expect(stage).toHaveBeenCalledWith("/repo", [file.path], null);
  await settle();

  ui.setModel((draft) => {
    draft.files.value[file.path] = { ...file, staged: true, unstaged: false };
    draft.summary.value.stagedCount = 1;
  });
  flush();

  fireEvent.click(
    ui.getByRole("button", { name: "Open diff for src/file.ts" }),
  );
  expect(ui.openDiff).toHaveBeenLastCalledWith(
    expect.objectContaining({ mode: "+", path: file.path }),
  );
  fireEvent.click(ui.getByRole("checkbox", { name: "Unstage src/file.ts" }));
  expect(unstage).toHaveBeenCalledWith("/repo", [file.path], null);
  await settle();
  expect(ui.getByRole("alert").textContent).toBe("index locked");
});

it("generates a staged commit message in the repository workspace", async () => {
  const env: WorkspaceEnv = { kind: "wsl", distro: "Debian" };
  const generate = vi.fn(async () => "Update staged files");
  const ui = panel({}, file, env, generate);
  const button = ui.getByRole<HTMLButtonElement>("button", {
    name: "Generate commit message",
  });
  expect(button.disabled).toBe(true);
  const generateTip = ui.getByRole("group", {
    name: "Generate commit message",
  });
  expect(generateTip.tabIndex).toBe(0);
  generateTip.focus();
  expect((await screen.findByRole("tooltip")).textContent).toBe(
    "Stage changes to generate a commit message (Ctrl+G)",
  );
  expect(generateTip.getAttribute("aria-describedby")).toBe(
    screen.getByRole("tooltip").id,
  );
  fireEvent.keyDown(generateTip, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());

  const commitButton = ui.getByRole<HTMLButtonElement>("button", {
    name: "Commit all 1",
  });
  expect(commitButton.disabled).toBe(true);
  const commitTip = ui.getByRole("group", {
    name: "Enter a commit message to enable commit.",
  });
  fireEvent.pointerEnter(commitTip, { pointerType: "mouse" });
  expect((await screen.findByRole("tooltip")).textContent).toBe(
    "Enter a commit message to enable commit.",
  );
  fireEvent.pointerLeave(commitTip, { pointerType: "mouse" });
  await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());

  ui.setModel((draft) => {
    draft.summary.value.stagedCount = 1;
  });
  flush();
  expect(button.disabled).toBe(false);
  fireEvent.keyDown(ui.getByRole("textbox", { name: "Commit message" }), {
    key: "G",
    ctrlKey: true,
  });
  await settle();
  expect(generate).toHaveBeenCalledExactlyOnceWith("/repo", env);
  expect(
    ui.getByRole<HTMLTextAreaElement>("textbox", { name: "Commit message" })
      .value,
  ).toBe("Update staged files");
});

it("confirms file discard and preserves the draft on a failed commit", async () => {
  const discard = vi.spyOn(commands, "gitDiscard").mockResolvedValue(null);
  const commit = vi
    .spyOn(commands, "gitCommit")
    .mockRejectedValueOnce("pre-commit failed")
    .mockResolvedValueOnce({ commitSha: "123456789", summary: "Updated" });
  const ui = panel({ stagedCount: 1 }, { ...file, untracked: true });
  fireEvent.click(ui.getByRole("button", { name: `Discard ${file.path}` }));
  flush();
  expect(discard).not.toHaveBeenCalled();
  fireEvent.click(await screen.findByRole("button", { name: "Discard" }));
  expect(discard).toHaveBeenCalledWith(
    "/repo",
    [{ path: file.path, untracked: true }],
    null,
  );
  await settle();

  const message = ui.getByRole<HTMLTextAreaElement>("textbox", {
    name: "Commit message",
  });
  fireEvent.input(message, { target: { value: "Updated" } });
  flush();
  fireEvent.keyDown(message, { key: "Enter", ctrlKey: true });
  expect(commit).toHaveBeenLastCalledWith("/repo", "Updated", null);
  await settle();
  expect(message.value).toBe("Updated");
  expect(ui.getByRole("alert").textContent).toBe("pre-commit failed");

  fireEvent.input(message, { target: { value: "" } });
  await choose(ui, "Amend last commit");
  fireEvent.click(ui.getByRole("button", { name: "Amend" }));
  expect(commit).toHaveBeenLastCalledWith("/repo", { amend: "" }, null);
  await settle();
  expect(ui.getByText("Amended 1234567 Updated")).toBeTruthy();
});

it("reports remote progress and failures and checks out a selected branch", async () => {
  let finishFetch!: (value: null) => void;
  const fetch = vi.spyOn(commands, "gitFetch").mockImplementation(
    () =>
      new Promise((resolve) => {
        finishFetch = resolve;
      }),
  );
  const pull = vi
    .spyOn(commands, "gitPullFfOnly")
    .mockRejectedValue("cannot fast-forward");
  const push = vi
    .spyOn(commands, "gitPush")
    .mockResolvedValue({ remote: "origin", branch: "main", pushed: true });
  vi.spyOn(commands, "gitWorktreeList").mockResolvedValue([]);
  vi.spyOn(commands, "gitListBranches").mockResolvedValue({
    branches: [
      {
        name: "feature",
        kind: "local",
        worktreePath: null,
        isHead: false,
        isDetached: false,
      },
    ],
  });
  const checkout = vi
    .spyOn(commands, "gitCheckoutBranch")
    .mockResolvedValue(null);
  const ui = panel({ behind: 1 });
  expect(ui.queryByRole("button", { name: /^Push/ })).toBeNull();
  await choose(ui, "Fetch");
  expect(fetch).toHaveBeenCalledWith("/repo", null);
  expect(ui.getByText("Fetching…")).toBeTruthy();
  finishFetch(null);
  await settle();
  expect(ui.getByText("Fetch completed")).toBeTruthy();

  fireEvent.click(ui.getByRole("button", { name: "Pull 1 commit" }));
  expect(pull).toHaveBeenCalledWith("/repo", null);
  await settle();
  expect(ui.getByRole("alert").textContent).toBe("cannot fast-forward");

  ui.setModel((draft) => {
    draft.summary.value.behind = 0;
    draft.summary.value.ahead = 1;
  });
  flush();
  fireEvent.click(ui.getByRole("button", { name: "Push 1 commit" }));
  await settle();
  expect(push).toHaveBeenCalledWith("/repo", null, null);
  expect(ui.getByText("Pushed to origin/main")).toBeTruthy();

  fireEvent.click(ui.getByRole("button", { name: "Switch branch" }));
  await settle();
  fireEvent.click(await screen.findByRole("button", { name: "feature" }));
  await settle();
  expect(checkout).toHaveBeenCalledWith("/repo", "feature", null);
  expect(ui.getByText("Checked out feature")).toBeTruthy();
});

it("sends Rust hunk IDs and scopes, shows refusal, and confirms hunk discard", async () => {
  const discarded = vi.fn();
  onTestFinished(onFileRefresh(discarded));
  const load = vi.spyOn(commands, "gitDiffFile").mockResolvedValue(diff);
  const apply = vi
    .spyOn(commands, "gitApplyHunks")
    .mockResolvedValueOnce({
      applied: false,
      refusal: {
        code: "staleHunks",
        message: "Hunk changed",
        hunkIds: ["hunk-id"],
      },
    })
    .mockResolvedValueOnce({ applied: true, refusal: null });
  const ui = panel();
  fireEvent.click(ui.getByRole("button", { name: "Actions for src/file.ts" }));
  flush();
  fireEvent.click(
    await screen.findByRole("menuitem", { name: "Manage Unstaged Hunks…" }),
  );
  await settle();
  expect(load).toHaveBeenCalledWith(
    "/repo",
    { kind: "unstaged" },
    file.path,
    null,
    false,
    null,
  );

  const base = {
    scope: { kind: "unstaged" },
    path: file.path,
    oldPath: null,
    selection: { kind: "hunks", items: [{ id: "hunk-id" }] },
  };
  fireEvent.click(await screen.findByRole("button", { name: "Stage Hunk" }));
  await settle();
  expect(apply).toHaveBeenLastCalledWith(
    "/repo",
    { ...base, mode: "stage" },
    null,
  );
  expect(screen.getByRole("alert").textContent).toBe("Hunk changed");

  const discardHunk = screen.getByRole<HTMLButtonElement>("button", {
    name: "Discard Hunk",
  });
  await vi.waitFor(() => expect(discardHunk.disabled).toBe(false));
  fireEvent.click(discardHunk);
  flush();
  expect(apply).toHaveBeenCalledTimes(1);
  fireEvent.click(await screen.findByRole("button", { name: "Discard" }));
  await settle();
  expect(apply).toHaveBeenLastCalledWith(
    "/repo",
    { ...base, mode: "revert" },
    null,
  );
  expect(screen.getByText("Hunk discarded.")).toBeTruthy();
  expect(discarded).toHaveBeenCalledExactlyOnceWith(
    null,
    new Set(["/repo/src/file.ts"]),
  );
});

it("unstages a single hunk from the index without exposing a worktree discard action", async () => {
  const load = vi.spyOn(commands, "gitDiffFile").mockResolvedValue(diff);
  const apply = vi
    .spyOn(commands, "gitApplyHunks")
    .mockResolvedValue({ applied: true, refusal: null });
  const ui = panel(
    { stagedCount: 1 },
    { ...file, staged: true, unstaged: false },
  );
  fireEvent.click(ui.getByRole("button", { name: "Actions for src/file.ts" }));
  flush();
  fireEvent.click(
    await screen.findByRole("menuitem", { name: "Manage Staged Hunks…" }),
  );
  await settle();
  expect(load).toHaveBeenCalledWith(
    "/repo",
    { kind: "staged" },
    file.path,
    null,
    false,
    null,
  );
  const unstage = await screen.findByRole("button", { name: "Unstage Hunk" });
  expect(screen.queryByRole("button", { name: "Discard Hunk" })).toBeNull();
  fireEvent.click(unstage);
  await settle();
  expect(apply).toHaveBeenCalledWith(
    "/repo",
    {
      scope: { kind: "staged" },
      path: file.path,
      oldPath: null,
      mode: "unstage",
      selection: { kind: "hunks", items: [{ id: "hunk-id" }] },
    },
    null,
  );
  expect(screen.getByText("Hunk unstaged.")).toBeTruthy();
});

it("retains the current repository draft and selection through opening a diff and hiding the panel", async () => {
  let finishCommit!: (result: { commitSha: string; summary: string }) => void;
  const commit = vi.spyOn(commands, "gitCommit").mockImplementation(
    () =>
      new Promise((resolve) => {
        finishCommit = resolve;
      }),
  );
  const ui = panel({ stagedCount: 1 });
  const draft = () =>
    ui.getByRole<HTMLTextAreaElement>("textbox", { name: "Commit message" });
  fireEvent.input(draft(), { target: { value: "Keep this draft" } });
  flush();
  fireEvent.click(
    ui.getByRole("button", { name: "Open diff for src/file.ts" }),
  );
  flush();
  expect(draft().value).toBe("Keep this draft");
  expect(ui.getByRole("option").getAttribute("aria-selected")).toBe("true");

  ui.setVisible(false);
  ui.setRepo(undefined);
  flush();
  expect(ui.queryByRole("textbox")).toBeNull();
  ui.setRepo({ ...topics });
  ui.setVisible(true);
  flush();
  expect(draft().value).toBe("Keep this draft");
  expect(ui.getByRole("option").getAttribute("aria-selected")).toBe("true");
  expect(
    ui.getByRole<HTMLButtonElement>("button", {
      name: "Generate commit message",
    }).disabled,
  ).toBe(true);

  fireEvent.click(ui.getByRole("button", { name: "Commit" }));
  ui.setVisible(false);
  flush();
  finishCommit({ commitSha: "12345678", summary: "Keep this draft" });
  await settle();
  ui.setVisible(true);
  flush();
  expect(commit).toHaveBeenCalledOnce();
  expect(draft().value).toBe("");
});

it.each([
  ["a completed discard", null],
  ["a failed clean after restore", "Cannot remove untracked.txt"],
] as const)(
  "refreshes only the requested worktree files after %s",
  async (_, failure) => {
    const discarded = vi.fn();
    onTestFinished(onFileRefresh(discarded));
    const discard = vi.spyOn(commands, "gitDiscard").mockResolvedValue(null);
    if (failure) discard.mockRejectedValueOnce(failure);
    const ui = panel();
    ui.setModel((draft) => {
      draft.files.value["untracked.txt"] = {
        ...file,
        path: "untracked.txt",
        untracked: true,
      };
      draft.files.value["staged.ts"] = {
        ...file,
        path: "staged.ts",
        staged: true,
        unstaged: false,
      };
    });
    flush();
    fireEvent.click(
      ui.getByRole("button", { name: "Discard all unstaged changes" }),
    );
    flush();
    expect(discard).not.toHaveBeenCalled();
    expect(
      await screen.findByText(
        "Discard unstaged changes in 2 files? This cannot be undone.",
      ),
    ).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "Discard" }));
    await settle();
    expect(discard).toHaveBeenCalledWith(
      "/repo",
      [
        { path: file.path, untracked: false },
        { path: "untracked.txt", untracked: true },
      ],
      null,
    );
    if (failure) expect(ui.getByRole("alert").textContent).toBe(failure);
    expect(discarded).toHaveBeenCalledExactlyOnceWith(
      null,
      new Set(["/repo/src/file.ts", "/repo/untracked.txt"]),
    );
  },
);

it("rechecks a collapsed untracked directory when clean stops partway through it", async () => {
  const refresh = vi.fn();
  onTestFinished(onFileRefresh(refresh));
  vi.spyOn(commands, "gitDiscard").mockRejectedValueOnce("file locked");
  const ui = panel({}, { ...file, path: "generated/", untracked: true });
  fireEvent.click(ui.getByRole("button", { name: "Discard generated/" }));
  flush();
  fireEvent.click(await screen.findByRole("button", { name: "Discard" }));
  await settle();
  expect(ui.getByRole("alert").textContent).toBe("file locked");
  expect(refresh).toHaveBeenCalledExactlyOnceWith(
    null,
    new Set(["/repo/generated/"]),
  );
});

it("does not invalidate open files when Git rejects a single file discard", async () => {
  const discarded = vi.fn();
  onTestFinished(onFileRefresh(discarded));
  vi.spyOn(commands, "gitDiscard").mockRejectedValueOnce("index locked");
  const ui = panel();
  fireEvent.click(ui.getByRole("button", { name: `Discard ${file.path}` }));
  flush();
  fireEvent.click(await screen.findByRole("button", { name: "Discard" }));
  await settle();
  expect(ui.getByRole("alert").textContent).toBe("index locked");
  expect(discarded).not.toHaveBeenCalled();
});

it("preserves literal POSIX backslashes when opening a file from its context menu", async () => {
  const path = "src/literal\\name.ts";
  const ui = panel({}, { ...file, path });
  const trigger = ui.getByRole("button", { name: `Actions for ${path}` });
  trigger.focus();
  fireEvent.keyDown(trigger, { key: "ArrowUp" });
  const destructive = await screen.findByRole("menuitem", {
    name: "Discard Changes",
  });
  expect(destructive.dataset.variant).toBe("destructive");
  expect(screen.getAllByRole("separator").length).toBeGreaterThan(1);
  fireEvent.keyDown(document.activeElement ?? destructive, { key: "Escape" });
  expect(document.activeElement).toBe(trigger);
  fireEvent.click(trigger);
  fireEvent.click(await screen.findByRole("menuitem", { name: "Open File" }));
  expect(ui.openFile).toHaveBeenCalledWith(`/repo/${path}`);
});

it.each([
  ["Copy Relative Path", "src/a b.ts"],
  ["Copy Absolute Path", "/repo/src/a b.ts"],
])(
  "waits for %s before an immediate terminal paste",
  async (name, expected) => {
    vi.stubGlobal("isTauri", true);
    const path = "src/a b.ts";
    const ui = panel({}, { ...file, path }, { kind: "wsl", distro: "Ubuntu" });
    fireEvent.click(ui.getByRole("button", { name: `Actions for ${path}` }));
    flush();
    fireEvent.click(await screen.findByRole("menuitem", { name }));
    await expect(readTerminalClipboard()).resolves.toBe(expected);
    expect(writeText).toHaveBeenLastCalledWith(expected);
  },
);

it("passes a host UNC path to the native opener for WSL reveal", async () => {
  const ui = panel({}, file, { kind: "wsl", distro: "Ubuntu" });
  fireEvent.click(ui.getByRole("button", { name: `Actions for ${file.path}` }));
  flush();
  fireEvent.click(await screen.findByRole("menuitem", { name: /^Reveal in / }));
  expect(revealItemInDir).toHaveBeenCalledWith(
    `//wsl.localhost/Ubuntu/repo/${file.path}`,
  );
});

it("keeps running actions and timed feedback scoped to their repository", async () => {
  vi.useFakeTimers();
  try {
    let finish!: (value: null) => void;
    const fetch = vi.spyOn(commands, "gitFetch").mockImplementation(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
    const ui = panel();
    await choose(ui, "Fetch");
    flush();
    expect(ui.getByText("Fetching…")).toBeTruthy();
    ui.setRepo({ ...topics, repoId: "2", repoRoot: "/other" });
    flush();
    expect(ui.queryByText("Fetching…")).toBeNull();

    ui.setRepo({ ...topics });
    flush();
    expect(ui.getByText("Fetching…")).toBeTruthy();
    fireEvent.click(ui.getByRole("button", { name: "Git actions" }));
    flush();
    const again = screen.getByRole<HTMLButtonElement>("menuitem", {
      name: "Fetch",
    });
    expect(again.disabled).toBe(true);
    fireEvent.keyDown(again, { key: "Escape" });
    expect(fetch).toHaveBeenCalledOnce();
    ui.setRepo({ ...topics, repoId: "2", repoRoot: "/other" });
    flush();
    finish(null);
    await settle();
    expect(ui.queryByText("Fetch completed")).toBeNull();
    ui.setRepo({ ...topics });
    flush();
    expect(ui.getByText("Fetch completed")).toBeTruthy();
    vi.advanceTimersByTime(3900);
    flush();
    expect(ui.queryByText("Fetch completed")).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

it("replaces repository controls with a retry and restores the clean tree", () => {
  const ui = panel({ localError: "Unable to read status" });
  expect(ui.getByText("Unable to read status")).toBeTruthy();
  expect(ui.queryByRole("textbox", { name: "Commit message" })).toBeNull();
  expect(ui.queryByRole("option")).toBeNull();
  const refresh = vi.spyOn(commands, "scmRefresh").mockResolvedValue(null);
  fireEvent.click(ui.getByRole("button", { name: "Try again" }));
  expect(refresh).toHaveBeenCalledWith(topics.repoId, "auto", "session");
  ui.setModel((draft) => {
    draft.summary.value.localError = null;
    delete draft.files.value[file.path];
  });
  flush();
  expect(ui.getByText("No changes")).toBeTruthy();
  expect(ui.queryByRole("textbox", { name: "Commit message" })).toBeNull();
});

it("refreshes the captured WSL checkout even if the panel switches before completion", async () => {
  let finish!: (value: null) => void;
  vi.spyOn(commands, "scmRefresh").mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const env = { kind: "wsl", distro: "Debian" } as const;
  const ui = panel({}, file, env);
  const changed = vi.fn();
  onTestFinished(onRepositoryChanged(changed));
  await choose(ui, "Refresh");
  ui.setRepo({ ...topics, repoId: "2", repoRoot: "/other" });
  flush();
  finish(null);
  await settle();
  expect(changed).toHaveBeenCalledExactlyOnceWith("/repo", env, "refresh");
});

function mountHistory(workspace: WorkspaceEnv | null) {
  const remote = vi
    .spyOn(commands, "gitHistoryRemoteWeb")
    .mockResolvedValue(null);
  const history = vi.spyOn(commands, "gitHistoryPage").mockResolvedValue({
    commits: [],
    rows: [],
    railWidth: 22,
    nextCursor: null,
  });
  const log = render(() => (
    <GitHistoryPane
      repoRoot="/repo"
      workspace={workspace}
      active
      onOpenFile={vi.fn()}
    />
  ));
  return { log, history, remote };
}

it.each([
  { truncated: false, early: "head", reads: 2 },
  { truncated: false, early: "refs", reads: 3 },
  { truncated: true, early: "head", reads: 3 },
  { truncated: false, early: null, reads: 2 },
  { truncated: true, early: null, reads: 2 },
])(
  "reconciles a pull in its original checkout with truncated=$truncated and early=$early",
  async ({ truncated, early, reads }) => {
    vi.useFakeTimers();
    try {
      vi.spyOn(commands, "gitWatch").mockResolvedValue({
        watching: true,
        repo: "watch",
        watchedDirs: 3,
        truncated,
        reason: null,
      });
      vi.spyOn(commands, "gitUnwatch").mockResolvedValue(null);
      let finish!: (value: null) => void;
      vi.spyOn(commands, "gitPullFfOnly").mockImplementation(
        () =>
          new Promise((resolve) => {
            finish = resolve;
          }),
      );
      const ui = panel({ behind: 1 });
      const { history, remote } = mountHistory(null);
      await vi.advanceTimersByTimeAsync(0);
      expect(history).toHaveBeenCalledOnce();
      expect(remote).toHaveBeenCalledOnce();
      const changed = (kind: string) =>
        events.listen.mock.calls[0][1]({
          payload: { repo: "watch", kinds: [kind] },
        });
      fireEvent.click(ui.getByRole("button", { name: "Pull 1 commit" }));
      ui.setRepo({ ...topics, repoId: "2", repoRoot: "/other" });
      flush();
      await vi.advanceTimersByTimeAsync(330);
      if (early) changed(early);
      await vi.advanceTimersByTimeAsync(770);
      if (early) expect(history).toHaveBeenCalledTimes(2);
      finish(null);
      await vi.advanceTimersByTimeAsync(230);
      expect(history).toHaveBeenCalledTimes(early ? 2 : 1);
      if (!early) changed("head");
      await vi.advanceTimersByTimeAsync(120);
      expect(history).toHaveBeenCalledTimes(reads);
      expect(remote).toHaveBeenCalledTimes(reads);
      expect(history).toHaveBeenLastCalledWith("/repo", 30, null, null);
      changed("head");
      await vi.advanceTimersByTimeAsync(500);
      expect(history).toHaveBeenCalledTimes(reads + 1);
      expect(remote).toHaveBeenCalledTimes(reads + 1);
    } finally {
      vi.useRealTimers();
    }
  },
);

it("refreshes WSL history on commit, pull and checkout but not stage or discard", async () => {
  vi.spyOn(commands, "gitWorktreeList").mockResolvedValue([]);
  const workspace = { kind: "wsl", distro: "Demo" } as const;
  const stage = vi.spyOn(commands, "gitStage").mockResolvedValue(null);
  const discard = vi.spyOn(commands, "gitDiscard").mockResolvedValue(null);
  vi.spyOn(commands, "gitCommit").mockResolvedValue({
    commitSha: "123456789",
    summary: "Updated",
  });
  vi.spyOn(commands, "gitPullFfOnly").mockResolvedValue(null);
  vi.spyOn(commands, "gitListBranches").mockResolvedValue({
    branches: [
      {
        name: "feature",
        kind: "local",
        worktreePath: null,
        isHead: false,
        isDetached: false,
      },
    ],
  });
  vi.spyOn(commands, "gitCheckoutBranch").mockResolvedValue(null);
  const ui = panel({ stagedCount: 1, behind: 1 }, file, workspace);
  const { log, history } = mountHistory(workspace);
  await log.findByText("No commits yet");
  fireEvent.click(ui.getByRole("checkbox", { name: "Stage src/file.ts" }));
  await settle();
  expect(stage).toHaveBeenCalledOnce();
  fireEvent.click(ui.getByRole("button", { name: `Discard ${file.path}` }));
  fireEvent.click(await screen.findByRole("button", { name: "Discard" }));
  await settle();
  expect(discard).toHaveBeenCalledOnce();
  expect(history).toHaveBeenCalledExactlyOnceWith("/repo", 30, null, workspace);

  const message = ui.getByRole("textbox", { name: "Commit message" });
  fireEvent.input(message, { target: { value: "Updated" } });
  flush();
  fireEvent.click(ui.getByRole("button", { name: "Commit" }));
  await settle();
  expect(commands.gitCommit).toHaveBeenCalledOnce();
  expect.soft(history).toHaveBeenCalledTimes(2);
  fireEvent.click(ui.getByRole("button", { name: "Pull 1 commit" }));
  await settle();
  expect(commands.gitPullFfOnly).toHaveBeenCalledOnce();
  expect.soft(history).toHaveBeenCalledTimes(3);
  fireEvent.click(ui.getByRole("button", { name: "Switch branch" }));
  fireEvent.click(
    await screen.findByRole("button", { name: "feature" }),
  );
  await settle();
  expect(commands.gitCheckoutBranch).toHaveBeenCalledOnce();
  expect(history).toHaveBeenCalledTimes(4);
});

it("invalidates working diffs after stage completes in the captured workspace", async () => {
  let finish!: (value: null) => void;
  vi.spyOn(commands, "gitStage").mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const env = { kind: "wsl", distro: "Debian" } as const;
  const ui = panel({}, file, env);
  const listener = vi.fn();
  const unsubscribe = onRepositoryChanged(listener);
  try {
    fireEvent.click(ui.getByRole("checkbox", { name: "Stage src/file.ts" }));
    expect(listener).not.toHaveBeenCalled();
    ui.setRepo({ ...topics, repoId: "2", repoRoot: "/other" });
    flush();
    finish(null);
    await settle();
    expect(listener).toHaveBeenCalledExactlyOnceWith("/repo", env, "mutation");
  } finally {
    unsubscribe();
  }
});

it("is one stop for Tab, because its rows have keys of their own", () => {
  const ui = panel();
  const list = ui.getByRole("listbox", { name: "Changed files" });
  for (const control of ui
    .getByRole("option")
    .querySelectorAll("button, input"))
    expect(control.getAttribute("tabindex")).toBe("-1");
  list.focus();
  flush();
  expect(list.getAttribute("aria-activedescendant")).toBe(
    ui.getByRole("option").id,
  );
});

it("commits everything when nothing is staged, but never over a conflict", async () => {
  const stage = vi.spyOn(commands, "gitStage").mockResolvedValue(null);
  const commit = vi
    .spyOn(commands, "gitCommit")
    .mockResolvedValue({ commitSha: "123456789", summary: "All" });
  const ui = panel({}, { ...file, indexStatus: "U", worktreeStatus: "U" });
  const message = ui.getByRole("textbox", { name: "Commit message" });
  fireEvent.input(message, { target: { value: "All" } });
  flush();
  fireEvent.keyDown(message, { key: "Enter", ctrlKey: true });
  expect(ui.getByRole("group", { name: /conflicts/ })).toBeTruthy();
  expect(stage).not.toHaveBeenCalled();

  ui.setModel((draft) => {
    draft.files.value[file.path] = file;
  });
  flush();
  fireEvent.click(ui.getByRole("button", { name: "Commit all 1" }));
  await settle();
  await settle();
  expect(stage).toHaveBeenCalledWith("/repo", [file.path], null);
  expect(commit).toHaveBeenCalledWith("/repo", "All", null);
});

it("offers what comes next while there is nothing to commit", async () => {
  const url = vi.spyOn(commands, "gitRemoteUrl").mockResolvedValue("x");
  const pull = vi.spyOn(commands, "gitPullFfOnly").mockResolvedValue(null);
  const push = vi
    .spyOn(commands, "gitPush")
    .mockResolvedValue({ remote: "origin", branch: "main", pushed: true });
  const ui = panel({ behind: 2 });
  ui.setModel((draft) => {
    delete draft.files.value[file.path];
  });
  flush();
  fireEvent.click(ui.getByRole("button", { name: "Pull 2 commits" }));
  await settle();
  expect(pull).toHaveBeenCalledWith("/repo", null);
  expect(url).not.toHaveBeenCalled();

  ui.setModel((draft) => {
    draft.summary.value.behind = 0;
  });
  flush();
  expect(ui.getByText("Up to date")).toBeTruthy();

  ui.setModel((draft) => {
    draft.summary.value.upstream = null;
  });
  flush();
  fireEvent.click(await ui.findByRole("button", { name: "Publish branch" }));
  await settle();
  expect(push).toHaveBeenCalledWith("/repo", true, null);
});

it("publishes a branch with changes only from the menu", async () => {
  const push = vi
    .spyOn(commands, "gitPush")
    .mockResolvedValue({ remote: "origin", branch: "main", pushed: true });
  const ui = panel({ upstream: null });
  expect(ui.queryByRole("button", { name: /Push|Publish/ })).toBeNull();
  await choose(ui, "Publish branch");
  await settle();
  expect(push).toHaveBeenCalledWith("/repo", true, null);
  expect(ui.getByText("Published to origin/main")).toBeTruthy();
});
