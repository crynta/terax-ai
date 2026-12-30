import type { GitDiffContentResult, Tab } from "@/core/commands";
import { notifyRepositoryChanged } from "@/core/gitChanges";
import type { DiffSearch } from "@/features/panes";
import { ThemeProvider } from "@/features/theme/ThemeProvider";
import { EditorView } from "@codemirror/view";
import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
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

it("registers find for a commit diff, reveals a folded match and releases the view", async () => {
  const unchanged = Array.from({ length: 40 }, (_, i) => `line ${i}\n`).join(
    "",
  );
  commands.gitCommitFileDiff.mockResolvedValue({
    ...textDiff,
    originalContent: `${unchanged}old`,
    modifiedContent: `${unchanged}new`,
  });
  let search: DiffSearch["search"] | undefined;
  const release = vi.fn();
  const ui = render(() => (
    <ThemeProvider defaultMode="dark">
      <GitDiffPane
        tab={commit}
        env={null}
        editorTheme="auto"
        registerCapabilities={(next) => {
          search = next.search;
          return release;
        }}
      />
    </ThemeProvider>
  ));
  await waitFor(() =>
    expect(ui.container.querySelector(".cm-collapsedLines")).toBeTruthy(),
  );
  expect(search?.kind).toBe("editor");
  search?.open();
  const input = await ui.findByRole("textbox", { name: "Find" });
  expect(input.closest("search")?.getAttribute("aria-label")).toBe(
    "Find in modified file",
  );
  expect(ui.queryByRole("button", { name: "Toggle replace" })).toBeNull();
  fireEvent.input(input, { target: { value: "line 20" } });
  flush();
  expect(ui.container.querySelector(".cm-collapsedLines")).toBeNull();
  expect(ui.getByRole("status", { name: "Search matches" }).textContent).toBe(
    "1 of 1",
  );
  const view = EditorView.findFromDOM(ui.getByLabelText("File diff"));
  expect(view?.state.selection.main.from).toBe(unchanged.indexOf("line 20"));
  fireEvent.keyDown(input, { key: "Escape" });
  flush();
  expect(document.activeElement).toBe(view?.contentDOM);
  ui.unmount();
  expect(release).toHaveBeenCalledOnce();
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
