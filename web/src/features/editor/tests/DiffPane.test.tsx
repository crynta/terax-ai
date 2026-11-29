import { commands } from "@/core/commands";
import { AiDiffPane, GitDiffPane } from "@/features/editor/DiffPane";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@/core/commands", () => ({
  commands: { gitDiffContent: vi.fn(), gitCommitFileDiff: vi.fn() },
}));
vi.mock("@/core/state", () => ({
  useTopic: () => ({
    value: { originalContent: "before\n", proposedContent: "after\n" },
  }),
}));
vi.mock("@/features/editor/editorPreferences", async (original) => {
  const module =
    await original<typeof import("@/features/editor/editorPreferences")>();
  return {
    ...module,
    useEditorPreferences: () => () => module.defaultEditorPreferences,
  };
});
afterEach(cleanup);

it("opens the staged rename in its environment and renders a read-only merge", async () => {
  vi.mocked(commands.gitDiffContent).mockResolvedValue({
    originalContent: "old\n",
    modifiedContent: "new\n",
    isBinary: false,
    truncated: false,
    fallbackPatch: "",
  });
  const env = { kind: "wsl", distro: "Debian" } as const;
  const view = render(() => (
    <GitDiffPane
      workspace={env}
      tab={{
        kind: "git-diff",
        id: 2,
        title: "Diff",
        cold: false,
        preview: false,
        path: "new.txt",
        originalPath: "old.txt",
        repoRoot: "/repo",
        mode: "+",
      }}
    />
  ));
  await vi.waitFor(() =>
    expect(view.container.querySelector(".cm-content")?.textContent).toContain(
      "new",
    ),
  );
  expect(
    view.container
      .querySelector(".cm-content")
      ?.getAttribute("contenteditable"),
  ).toBe("false");
  expect(
    view.container.querySelector(".cm-deletedChunk")?.textContent,
  ).toContain("old");
  expect(commands.gitDiffContent).toHaveBeenCalledWith(
    "/repo",
    "new.txt",
    true,
    "old.txt",
    env,
  );
});

it("shows the patch fallback for truncated commit content", async () => {
  vi.mocked(commands.gitCommitFileDiff).mockResolvedValue({
    originalContent: "",
    modifiedContent: "",
    isBinary: false,
    truncated: true,
    fallbackPatch: "@@ -1 +1 @@\n-a\n+b",
  });
  const view = render(() => (
    <GitDiffPane
      tab={{
        kind: "git-commit-file",
        id: 3,
        title: "Commit",
        cold: false,
        path: "src.rs",
        originalPath: null,
        repoRoot: "/repo",
        sha: "abc123",
        shortSha: "abc",
        subject: "update",
      }}
    />
  ));
  await view.findByText("Large file / patch view");
  expect(view.container.querySelector("pre")?.textContent).toContain("-a\n+b");
  expect(view.container.querySelector(".cm-editor")).toBeNull();
  expect(commands.gitCommitFileDiff).toHaveBeenCalledWith(
    "/repo",
    "abc123",
    "src.rs",
    null,
    null,
  );
});

it("surfaces a failed review decision and leaves the pending status intact", async () => {
  const review = vi.fn(async () => {
    throw new Error("The displaced version was preserved");
  });
  const view = render(() => (
    <AiDiffPane
      tab={{
        kind: "ai-diff",
        id: 1,
        title: "Review",
        cold: false,
        path: "app.txt",
        approvalId: "approve-1",
        status: "pending",
        isNewFile: false,
      }}
      review={review}
    />
  ));
  fireEvent.click(view.getByRole("button", { name: "Accept" }));
  expect(await view.findByRole("alert")).toHaveProperty(
    "textContent",
    "Error: The displaced version was preserved",
  );
  expect(review).toHaveBeenCalledWith("approve-1", true);
  expect(view.getByText("Pending review")).toBeDefined();
});
