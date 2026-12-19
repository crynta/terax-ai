import { ChatComposer, type Draft } from "@/features/chat/ChatComposer";
import { commands, type WorkspaceEnv } from "@/core/commands";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { composerTrigger, createComposerPicker } from "../composerPicker";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("searches from the caret and leaves embedded # and @ characters alone", () => {
  expect(composerTrigger("inspect @src next", 12)).toEqual({
    start: 8,
    end: 12,
    kind: "@",
    query: "src",
  });
  expect(composerTrigger("owner@domain", 12)).toBeUndefined();
  expect(composerTrigger("issue#10", 8)).toBeUndefined();
});

it("keeps stale file results out of the active snippet picker", async () => {
  const search = vi.spyOn(commands, "fsSearch");
  let finish!: (v: Awaited<ReturnType<typeof commands.fsSearch>>) => void;
  search.mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  vi.spyOn(commands, "aiSnippetsLoad").mockResolvedValue([
    { handle: "docs", name: "Update docs" },
  ]);
  let picker!: ReturnType<typeof createComposerPicker>;
  render(() => {
    picker = createComposerPicker(
      () => "/workspace",
      () => ({ kind: "local" }),
    );
    return null;
  });
  picker.setTrigger(composerTrigger("@src", 4));
  flush();
  await waitFor(() => expect(search).toHaveBeenCalledOnce());
  picker.setTrigger(composerTrigger("#doc", 4));
  flush();
  await waitFor(() => expect(picker.choices()[0]?.token).toBe("#docs"));
  finish({ hits: [], cancelled: false, truncated: false });
  await Promise.resolve();
  flush();
  expect(picker.choices()[0]?.token).toBe("#docs");
});

it("retains a file result while the next query is in flight", async () => {
  const search = vi.spyOn(commands, "fsSearch").mockResolvedValueOnce({
    hits: [
      {
        path: "/workspace/src/a.ts",
        rel: "src/a.ts",
        name: "a.ts",
        is_dir: false,
        score: 1,
      },
    ],
    cancelled: false,
    truncated: false,
  });
  let finish!: (v: Awaited<ReturnType<typeof commands.fsSearch>>) => void;
  search.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  let picker!: ReturnType<typeof createComposerPicker>;
  render(() => {
    picker = createComposerPicker(
      () => "/workspace",
      () => ({ kind: "local" }),
    );
    return null;
  });
  picker.setTrigger(composerTrigger("@src", 4));
  flush();
  await waitFor(() => expect(picker.choices()[0]?.token).toBe("a.ts"));
  picker.setTrigger(composerTrigger("@src/b", 6));
  flush();
  await waitFor(() => expect(search).toHaveBeenCalledTimes(2));
  expect(picker.searching()).toBe(true);
  expect(picker.choices()[0]?.token).toBe("a.ts");
  finish({ hits: [], cancelled: false, truncated: false });
  await waitFor(() => expect(picker.choices()).toEqual([]));
});

function renderComposer() {
  const [workspace, setWorkspace] = createSignal<WorkspaceEnv>({
    kind: "local",
  });
  const [draft, setDraft] = createSignal<Draft>({
    text: "",
    attachments: [],
    paths: [],
  });
  const submit = vi.fn();
  render(() => (
    <ChatComposer
      sessionId={null}
      draft={draft()}
      workspaceRoot="/work"
      workspace={workspace()}
      busy={false}
      enabled
      cancelPending={false}
      modelId=""
      models={[]}
      favoriteModelIds={[]}
      recentModelIds={[]}
      planMode={false}
      pendingEdits={0}
      onDraft={setDraft}
      onModel={vi.fn()}
      onFavoriteModel={vi.fn()}
      onPlanMode={vi.fn()}
      onReview={vi.fn()}
      onSettings={vi.fn()}
      onSubmit={submit}
      onCancel={vi.fn()}
      onError={vi.fn()}
    />
  ));
  const input = screen.getByRole("textbox", { name: "Message" });
  return { input, draft, submit, setWorkspace };
}

it.each(["paste", "beforeinput", "input"])(
  "keeps multiline text in the draft when Enter accompanies %s",
  async (source) => {
    const { input, draft, submit } = renderComposer();
    const text = "first line\nsecond line";
    if (source === "paste") {
      fireEvent.paste(input, {
        clipboardData: { files: [], getData: () => text },
      });
    } else if (source === "beforeinput") {
      fireEvent(
        input,
        new InputEvent("beforeinput", {
          bubbles: true,
          inputType: "insertFromPaste",
          data: text,
        }),
      );
    }
    fireEvent.input(input, {
      inputType: source === "input" ? "insertFromPaste" : "insertText",
      target: { value: text },
    });
    flush();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(draft().text).toBe(text);
    expect(submit).not.toHaveBeenCalled();

    await new Promise((resolve) => setTimeout(resolve, 0));
    fireEvent.keyDown(input, { key: "Enter" });
    expect(submit).toHaveBeenCalledOnce();
  },
);

it("leaves composition and modified Enter to the textarea", () => {
  const { input, draft, submit } = renderComposer();
  fireEvent.input(input, {
    inputType: "insertFromDictation",
    target: { value: "dictated text" },
  });
  flush();
  for (const init of [
    { isComposing: true },
    { keyCode: 229 },
    { shiftKey: true },
    { ctrlKey: true },
    { metaKey: true },
    { altKey: true },
  ]) {
    expect(fireEvent.keyDown(input, { key: "Enter", ...init })).toBe(true);
  }
  expect(submit).not.toHaveBeenCalled();
  expect(draft().text).toBe("dictated text");
  fireEvent.keyDown(input, { key: "Enter" });
  expect(submit).toHaveBeenCalledOnce();
});

it("does not submit a file query on Enter before the first result", async () => {
  vi.spyOn(commands, "fsSearch").mockResolvedValue({
    hits: [],
    cancelled: false,
    truncated: false,
  });
  const { input, draft, submit } = renderComposer();
  fireEvent.input(input, { target: { value: "read @draft" } });
  flush();
  expect(fireEvent.keyDown(input, { key: "Enter" })).toBe(false);
  expect(submit).not.toHaveBeenCalled();
  expect(draft().text).toBe("read @draft");
  await screen.findByText("No files found.");
  fireEvent.keyDown(input, { key: "Enter" });
  expect(submit).toHaveBeenCalledOnce();
});

it("leaves Shift+Tab available for keyboard navigation with the picker open", () => {
  const { input, draft } = renderComposer();
  fireEvent.input(input, { target: { value: "/pla" } });
  flush();
  expect(fireEvent.keyDown(input, { key: "Tab", shiftKey: true })).toBe(true);
  expect(draft().text).toBe("/pla");
});

function fileReply(name: string) {
  return {
    hits: [{ path: `/work/${name}`, rel: name, name, is_dir: false, score: 1 }],
    cancelled: false,
    truncated: false,
  };
}

it("keeps a retained result disabled while refreshing the same file query", async () => {
  let finish!: (reply: ReturnType<typeof fileReply>) => void;
  vi.spyOn(commands, "fsSearch")
    .mockResolvedValueOnce(fileReply("old.ts"))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
  const { input, draft, submit, setWorkspace } = renderComposer();
  fireEvent.input(input, { target: { value: "@src" } });
  await screen.findByRole("option", { name: "old.ts" });
  setWorkspace({ kind: "local" });
  await waitFor(() => expect(commands.fsSearch).toHaveBeenCalledTimes(2));
  const retained = screen.getByRole("option", { name: "old.ts" });
  fireEvent.click(retained);
  fireEvent.keyDown(input, { key: "Enter" });
  flush();
  expect(draft()).toMatchObject({ text: "@src", paths: [] });
  expect(submit).not.toHaveBeenCalled();
  expect(retained.hasAttribute("disabled")).toBe(true);
  finish(fileReply("new.ts"));
  fireEvent.click(await screen.findByRole("option", { name: "new.ts" }));
  flush();
  expect(draft().paths).toEqual(["/work/new.ts"]);
});

it.each(["Enter", "Tab", "click"])(
  "waits for the current file query before accepting with %s",
  async (key) => {
    let finish!: (reply: ReturnType<typeof fileReply>) => void;
    const next = new Promise<ReturnType<typeof fileReply>>((resolve) => {
      finish = resolve;
    });
    vi.spyOn(commands, "fsSearch")
      .mockResolvedValueOnce(fileReply("alpha.txt"))
      .mockReturnValueOnce(next);
    const { input, draft, submit } = renderComposer();
    fireEvent.input(input, { target: { value: "@alpha" } });
    await screen.findByRole("option", { name: "alpha.txt" });
    fireEvent.keyDown(input, { key: "Enter", keyCode: 229 });
    fireEvent.paste(input, { clipboardData: { files: [] } });
    fireEvent.keyDown(input, { key: "Enter" });
    flush();
    expect(draft()).toMatchObject({ text: "@alpha", paths: [] });
    expect(submit).not.toHaveBeenCalled();
    await new Promise((resolve) => setTimeout(resolve, 0));

    fireEvent.input(input, { target: { value: "@beta" } });
    flush();
    const stale = screen.getByRole("option", { name: "alpha.txt" });
    expect(screen.getByRole("listbox").getAttribute("aria-busy")).toBe("true");
    expect(stale.hasAttribute("disabled")).toBe(true);
    expect(input.hasAttribute("aria-activedescendant")).toBe(false);
    if (key === "click") fireEvent.click(stale);
    else fireEvent.keyDown(input, { key });
    flush();
    expect(draft()).toMatchObject({ text: "@beta", paths: [] });
    expect(submit).not.toHaveBeenCalled();

    finish(fileReply("beta.txt"));
    const fresh = await screen.findByRole("option", { name: "beta.txt" });
    expect(screen.getByRole("listbox").getAttribute("aria-busy")).toBe("false");
    expect(fresh.hasAttribute("disabled")).toBe(false);
    if (key === "click") fireEvent.click(fresh);
    else fireEvent.keyDown(input, { key });
    flush();
    expect(draft().paths).toEqual(["/work/beta.txt"]);
  },
);

it("keeps the active suggestion in view while arrowing through the list", async () => {
  vi.spyOn(commands, "fsSearch").mockResolvedValue({
    hits: Array.from({ length: 12 }, (_, index) => ({
      path: `/work/src/file-${index}.ts`,
      rel: `src/file-${index}.ts`,
      name: `file-${index}.ts`,
      is_dir: false,
      score: 1,
    })),
    cancelled: false,
    truncated: false,
  });
  const { input } = renderComposer();
  fireEvent.input(input, { target: { value: "@file" } });
  await screen.findByRole("option", { name: "src/file-0.ts" });
  const intoView = screen.getAllByRole("option").map((option) => {
    const spy = vi.fn();
    option.scrollIntoView = spy;
    return spy;
  });
  for (let step = 0; step < 11; step++)
    fireEvent.keyDown(input, { key: "ArrowDown" });
  flush();
  expect(intoView.at(-1)).toHaveBeenCalled();
});
