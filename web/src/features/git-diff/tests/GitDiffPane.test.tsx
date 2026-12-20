import type { GitDiffContentResult, Tab } from "@/core/commands";
import { notifyRepositoryChanged, requestFileRefresh } from "@/core/gitChanges";
import { ThemeProvider } from "@/features/theme/ThemeProvider";
import { EditorView } from "@codemirror/view";
import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { createSignal, flush, Show } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { GitDiffPane } from "../GitDiffPane";

const commands = vi.hoisted(() => ({
  gitDiffContent: vi.fn(),
  gitCommitFileDiff: vi.fn(),
  gitWatch: vi.fn(),
  gitUnwatch: vi.fn(),
}));
const events = vi.hoisted(() => ({ listen: vi.fn() }));
vi.mock("@/core/commands", () => ({ commands }));
vi.mock("@tauri-apps/api/event", () => events);
vi.mock("@/core/fonts", () => ({ detectMonoFontFamily: () => "monospace" }));

type WorkingTab = Extract<Tab, { kind: "git-diff" }>;
type CommitTab = Extract<Tab, { kind: "git-commit-file" }>;
const working: WorkingTab = {
  id: 1,
  kind: "git-diff",
  title: "file.ts",
  cold: false,
  preview: false,
  repoRoot: "/repo",
  path: "file.ts",
  originalPath: "previous.ts",
  mode: "+",
};
const commit: CommitTab = {
  id: 2,
  kind: "git-commit-file",
  title: "file.ts",
  cold: false,
  repoRoot: "/repo",
  path: "file.ts",
  originalPath: null,
  shortSha: "abc123",
  sha: "commit-sha",
  subject: "Update file",
};
const textDiff: GitDiffContentResult = {
  originalContent: 'const greeting = "Hello";\n',
  modifiedContent: 'const greeting = "Hi";\n',
  isBinary: false,
  fallbackPatch: "",
  truncated: false,
};

beforeEach(() => {
  vi.resetAllMocks();
  events.listen.mockResolvedValue(vi.fn());
  commands.gitWatch.mockResolvedValue({
    watching: false,
    repo: "/repo",
    watchedDirs: 0,
    truncated: false,
    reason: null,
  });
  commands.gitUnwatch.mockResolvedValue(null);
  vi.stubGlobal("matchMedia", () =>
    Object.assign(new EventTarget(), { matches: false }),
  );
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  if (!Range.prototype.getClientRects)
    Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
  if (!Range.prototype.getBoundingClientRect)
    Range.prototype.getBoundingClientRect = () => new DOMRect();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  document.documentElement.className = "";
});

it("loads a staged diff in the workspace and renders a syntax-highlighted read-only merge editor", async () => {
  commands.gitDiffContent.mockResolvedValue(textDiff);
  const [theme, setTheme] = createSignal<"github-light" | "github-dark">(
    "github-light",
  );
  const { container } = render(() => (
    <ThemeProvider defaultMode="light">
      <GitDiffPane
        tab={working}
        env={{ kind: "wsl", distro: "Debian" }}
        editorTheme={theme()}
      />
    </ThemeProvider>
  ));
  await waitFor(() =>
    expect(container.querySelector(".cm-deletedChunk")).toBeTruthy(),
  );
  const content = container.querySelector<HTMLElement>(".cm-content");
  if (!content) throw new Error("Missing CodeMirror content");
  const view = EditorView.findFromDOM(content);
  expect(commands.gitDiffContent).toHaveBeenCalledWith(
    "/repo",
    "file.ts",
    true,
    "previous.ts",
    { kind: "wsl", distro: "Debian" },
  );
  expect(view?.state.readOnly).toBe(true);
  expect(view?.state.doc.toString()).toBe(textDiff.modifiedContent);
  expect(content.getAttribute("contenteditable")).toBe("false");
  expect(container.querySelector(".cm-deletedChunk span[class]")).toBeTruthy();
  expect(container.querySelector(".cm-gutter.cm-lineNumbers")).toBeTruthy();
  const lightThemeClasses = view?.dom.className;

  setTheme("github-dark");
  flush();
  expect(view?.dom.className).not.toBe(lightThemeClasses);
  expect(EditorView.findFromDOM(content)).toBe(view);
  expect(commands.gitDiffContent).toHaveBeenCalledTimes(1);
});

it("loads the committed file and shows the large patch with hunk counts", async () => {
  const patch =
    "diff --git a/file.ts b/file.ts\n--- a/file.ts\n+++ b/file.ts\n@@ -1 +1,2 @@\n---old text\n+++new text\n+next\n";
  commands.gitCommitFileDiff.mockResolvedValue({
    ...textDiff,
    originalContent: "a".repeat(256 * 1024 + 1),
    fallbackPatch: patch,
  });
  const view = render(() => (
    <GitDiffPane tab={commit} env={null} editorTheme="auto" />
  ));
  expect(await view.findByText("Large file / patch view")).toBeTruthy();
  expect(commands.gitWatch).not.toHaveBeenCalled();
  expect(commands.gitCommitFileDiff).toHaveBeenCalledWith(
    "/repo",
    "commit-sha",
    "file.ts",
    null,
    null,
  );
  expect(view.getByText("abc123")).toBeTruthy();
  expect(view.getByText("+2")).toBeTruthy();
  expect(view.getByText("−1")).toBeTruthy();
  expect(view.container.querySelector("pre")?.textContent?.trim()).toBe(
    patch.trim(),
  );
  expect(view.container.querySelector(".cm-editor")).toBeNull();
});

it("discards stale working results and renders native errors and binary fallback", async () => {
  let resolveOld!: (result: GitDiffContentResult) => void;
  commands.gitDiffContent.mockImplementation(
    () =>
      new Promise((resolve) => {
        resolveOld = resolve;
      }),
  );
  commands.gitCommitFileDiff
    .mockRejectedValueOnce({ message: "Commit file vanished" })
    .mockResolvedValueOnce({ ...textDiff, isBinary: true });
  const [tab, setTab] = createSignal<WorkingTab | CommitTab>(working);
  const view = render(() => (
    <GitDiffPane tab={tab()} env={null} editorTheme="auto" />
  ));
  expect(await view.findByText("Loading diff…")).toBeTruthy();
  await waitFor(() => expect(resolveOld).toBeTypeOf("function"));

  setTab(commit);
  flush();
  expect((await view.findByRole("alert")).textContent).toBe(
    "Commit file vanished",
  );
  resolveOld(textDiff);
  await Promise.resolve();
  flush();
  expect(view.container.querySelector(".cm-editor")).toBeNull();

  setTab({ ...commit, sha: "another-commit" });
  flush();
  expect(await view.findByText("Binary / patch fallback")).toBeTruthy();
  expect(
    view.getByText("Diff preview is not available for this file."),
  ).toBeTruthy();
});

it("refreshes visible working diffs for matching repository changes and on reactivation", async () => {
  commands.gitDiffContent.mockResolvedValue({ ...textDiff, isBinary: true });
  const [active, setActive] = createSignal(true);
  const view = render(() => (
    <Show when={active()}>
      <GitDiffPane tab={working} env={null} editorTheme="auto" />
    </Show>
  ));
  expect(await view.findByText("Binary / patch fallback")).toBeTruthy();
  notifyRepositoryChanged("/other", null);
  notifyRepositoryChanged("/repo", { kind: "wsl", distro: "Debian" });
  flush();
  expect(commands.gitDiffContent).toHaveBeenCalledOnce();

  commands.gitDiffContent.mockResolvedValueOnce({
    ...textDiff,
    isBinary: true,
    fallbackPatch: "After mutation",
  });
  notifyRepositoryChanged("/repo", { kind: "local" });
  flush();
  expect(await view.findByText("After mutation")).toBeTruthy();

  setActive(false);
  flush();
  notifyRepositoryChanged("/repo", null);
  flush();
  expect(commands.gitDiffContent).toHaveBeenCalledTimes(2);
  setActive(true);
  flush();
  expect(await view.findByText("Binary / patch fallback")).toBeTruthy();
  expect(commands.gitDiffContent).toHaveBeenCalledTimes(3);
});

it("updates a tracked file under an ignored directory after a hunk discard without a watch event", async () => {
  const tab = { ...working, path: "build/tracked.ts", mode: "-" } as const;
  commands.gitWatch.mockResolvedValue({
    watching: true,
    repo: "repo-key",
    truncated: false,
  });
  const patch = (fallbackPatch: string) => ({
    ...textDiff,
    isBinary: true,
    fallbackPatch,
  });
  commands.gitDiffContent
    .mockResolvedValueOnce(patch("Before discard"))
    .mockResolvedValue(patch("Remaining changes"));
  const view = render(() => (
    <GitDiffPane tab={tab} env={null} editorTheme="auto" />
  ));
  await view.findByText("Before discard");
  requestFileRefresh("/repo", null, [tab.path]);
  notifyRepositoryChanged("/repo", null);
  await view.findByText("Remaining changes");
  expect(view.queryByText("Before discard")).toBeNull();
  expect(commands.gitDiffContent).toHaveBeenCalledTimes(2);
});

it("refreshes only the watched repository and releases the subscription", async () => {
  const stop = vi.fn();
  events.listen.mockResolvedValue(stop);
  commands.gitWatch.mockResolvedValue({
    watching: true,
    repo: "repo-key",
    truncated: false,
  });
  commands.gitDiffContent.mockResolvedValue(textDiff);
  const view = render(() => (
    <ThemeProvider defaultMode="light">
      <GitDiffPane tab={working} env={null} editorTheme="auto" />
    </ThemeProvider>
  ));
  await waitFor(() => expect(commands.gitWatch).toHaveBeenCalledOnce());
  const changed = events.listen.mock.calls[0][1];
  changed({ payload: { repo: "another-repo" } });
  window.dispatchEvent(new Event("focus"));
  flush();
  expect(commands.gitDiffContent).toHaveBeenCalledTimes(1);
  changed({ payload: { repo: "repo-key" } });
  flush();
  await waitFor(() => expect(commands.gitDiffContent).toHaveBeenCalledTimes(2));
  view.unmount();
  expect(stop).toHaveBeenCalledOnce();
  expect(commands.gitUnwatch).toHaveBeenCalledExactlyOnceWith("repo-key");
});

it.each([
  { watching: false, truncated: false },
  { watching: true, truncated: true },
])("refreshes on focus when monitoring is incomplete (%o)", async (watch) => {
  const stop = vi.fn();
  events.listen.mockResolvedValue(stop);
  commands.gitWatch.mockResolvedValue({ ...watch, repo: "repo-key" });
  commands.gitDiffContent.mockResolvedValue({ ...textDiff, isBinary: true });
  const view = render(() => (
    <GitDiffPane tab={working} env={null} editorTheme="auto" />
  ));
  await view.findByText("Binary / patch fallback");
  if (!watch.watching) await waitFor(() => expect(stop).toHaveBeenCalledOnce());
  window.dispatchEvent(new Event("focus"));
  flush();
  await waitFor(() => expect(commands.gitDiffContent).toHaveBeenCalledTimes(2));
  view.unmount();
  expect(stop).toHaveBeenCalledOnce();
  expect(commands.gitUnwatch).toHaveBeenCalledTimes(watch.watching ? 1 : 0);
});

it("leaves a staged diff alone on worktree-only writes", async () => {
  commands.gitWatch.mockResolvedValue({
    watching: true,
    repo: "key",
    truncated: false,
  });
  commands.gitDiffContent.mockResolvedValue({ ...textDiff, isBinary: true });
  const view = render(() => (
    <GitDiffPane tab={working} env={null} editorTheme="auto" />
  ));
  await view.findByText("Binary / patch fallback");
  const changed = events.listen.mock.calls[0][1];
  changed({ payload: { repo: "key", kinds: ["worktree"] } });
  changed({ payload: { repo: "key", kinds: ["refs"] } });
  flush();
  expect(commands.gitDiffContent).toHaveBeenCalledOnce();
  changed({ payload: { repo: "key", kinds: ["worktree", "index"] } });
  await waitFor(() => expect(commands.gitDiffContent).toHaveBeenCalledTimes(2));
});

it("does not lose an index mutation when a worktree event arrives first", async () => {
  commands.gitWatch.mockResolvedValue({
    watching: true,
    repo: "key",
    truncated: false,
  });
  const patch = (fallbackPatch: string) => ({
    ...textDiff,
    isBinary: true,
    fallbackPatch,
  });
  commands.gitDiffContent
    .mockResolvedValueOnce(patch("Old index"))
    .mockResolvedValue(patch("New index"));
  const view = render(() => (
    <GitDiffPane tab={working} env={null} editorTheme="auto" />
  ));
  await view.findByText("Old index");
  notifyRepositoryChanged("/repo", null);
  events.listen.mock.calls[0][1]({
    payload: { repo: "key", kinds: ["worktree"] },
  });
  await view.findByText("New index");
  expect(commands.gitDiffContent).toHaveBeenCalledTimes(2);
});

it("catches up when the file changed before the watch key arrived", async () => {
  let registered!: (info: unknown) => void;
  commands.gitWatch.mockImplementation(
    () =>
      new Promise((resolve) => {
        registered = resolve;
      }),
  );
  const patch = (fallbackPatch: string) => ({
    ...textDiff,
    isBinary: true,
    fallbackPatch,
  });
  commands.gitDiffContent
    .mockResolvedValueOnce(patch("Initial read"))
    .mockResolvedValue(patch("Saved during setup"));
  const view = render(() => (
    <GitDiffPane tab={working} env={null} editorTheme="auto" />
  ));
  await view.findByText("Initial read");
  events.listen.mock.calls[0][1]({
    payload: { repo: "canonical-key", kinds: ["worktree"] },
  });
  registered({ watching: true, truncated: false, repo: "canonical-key" });
  expect(await view.findByText("Saved during setup")).toBeTruthy();
  expect(commands.gitDiffContent).toHaveBeenCalledTimes(2);
  view.unmount();
  expect(commands.gitUnwatch).toHaveBeenCalledExactlyOnceWith("canonical-key");
});

it("retains the editor, focus and selection through a working tree refresh", async () => {
  commands.gitDiffContent.mockResolvedValueOnce(textDiff);
  const view = render(() => (
    <ThemeProvider defaultMode="light">
      <GitDiffPane tab={working} env={null} editorTheme="auto" />
    </ThemeProvider>
  ));
  await waitFor(() =>
    expect(view.container.querySelector(".cm-content")).toBeTruthy(),
  );
  const content = view.container.querySelector<HTMLElement>(".cm-content");
  if (!content) throw new Error("Missing CodeMirror content");
  const editor = EditorView.findFromDOM(content);
  if (!editor) throw new Error("Missing diff editor");
  editor.dispatch({ selection: { anchor: 6, head: 14 } });
  editor.focus();
  let finish!: (diff: GitDiffContentResult) => void;
  commands.gitDiffContent.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  notifyRepositoryChanged("/repo", null);
  flush();
  await waitFor(() => expect(finish).toBeTypeOf("function"));
  expect(view.queryByText("Loading diff…")).toBeNull();
  expect(document.activeElement).toBe(content);
  finish({
    ...textDiff,
    modifiedContent: `${textDiff.modifiedContent}const next = true;\n`,
  });
  await waitFor(() =>
    expect(editor.state.doc.toString()).toContain("const next"),
  );
  expect(
    editor.state.sliceDoc(
      editor.state.selection.main.from,
      editor.state.selection.main.to,
    ),
  ).toBe("greeting");
  expect(document.activeElement).toBe(content);
  expect(view.container.querySelector(".cm-content")).toBe(content);
});

it("coalesces repeated writes during a read and never publishes a stale patch", async () => {
  const patch = (fallbackPatch: string) => ({
    ...textDiff,
    isBinary: true,
    fallbackPatch,
  });
  let settle!: (result: GitDiffContentResult) => void;
  commands.gitWatch.mockResolvedValue({
    watching: true,
    repo: "root-key",
    truncated: false,
  });
  commands.gitDiffContent
    .mockResolvedValueOnce(patch("Initial"))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          settle = resolve;
        }),
    )
    .mockResolvedValueOnce(patch("Current"));
  const view = render(() => (
    <GitDiffPane tab={working} env={null} editorTheme="auto" />
  ));
  await view.findByText("Initial");
  const changed = events.listen.mock.calls[0][1];
  for (let i = 0; i < 100; i++)
    changed({ payload: { repo: "root-key", kinds: ["index"] } });
  expect(commands.gitDiffContent).toHaveBeenCalledTimes(2);
  settle(patch("Obsolete"));
  await view.findByText("Current");
  expect(view.queryByText("Obsolete")).toBeNull();
  expect(commands.gitDiffContent).toHaveBeenCalledTimes(3);
  commands.gitDiffContent.mockRejectedValueOnce({
    message: "File no longer available",
  });
  changed({ payload: { repo: "root-key", kinds: ["head"] } });
  expect((await view.findByRole("alert")).textContent).toBe(
    "File no longer available",
  );
  expect(view.queryByText("Current")).toBeNull();
  commands.gitDiffContent.mockResolvedValueOnce(patch("Recovered"));
  changed({ payload: { repo: "root-key", kinds: ["head"] } });
  await view.findByText("Recovered");
});

it("does no work for the old checkout after a switch or close", async () => {
  let settle!: (result: GitDiffContentResult) => void;
  const [tab, switchTo] = createSignal(working);
  const patch = (fallbackPatch: string) => ({
    ...textDiff,
    isBinary: true,
    fallbackPatch,
  });
  commands.gitWatch.mockImplementation(async (root: string) => ({
    watching: true,
    repo: root,
    truncated: false,
  }));
  commands.gitDiffContent
    .mockResolvedValueOnce(patch("First"))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          settle = resolve;
        }),
    )
    .mockResolvedValueOnce(patch("Second"));
  const view = render(() => (
    <GitDiffPane tab={tab()} env={null} editorTheme="auto" />
  ));
  await view.findByText("First");
  const old = events.listen.mock.calls[0][1];
  old({ payload: { repo: "/repo" } });
  old({ payload: { repo: "/repo" } });
  switchTo({ ...working, repoRoot: "/other/repo", mode: "-" });
  flush();
  await view.findByText("Second");
  old({ payload: { repo: "/repo" } });
  settle(patch("Late"));
  await Promise.resolve();
  flush();
  expect(view.queryByText("Late")).toBeNull();
  expect(view.getByText("Second")).toBeTruthy();
  view.unmount();
  window.dispatchEvent(new Event("focus"));
  expect(commands.gitDiffContent).toHaveBeenCalledTimes(3);
  expect(commands.gitUnwatch.mock.calls).toEqual([["/repo"], ["/other/repo"]]);
});
