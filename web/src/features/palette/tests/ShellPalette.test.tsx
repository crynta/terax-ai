import { ShellPalette } from "@/features/palette/ShellPalette";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const { search, recordUse, warm } = vi.hoisted(() => ({
  search: vi.fn(),
  warm: vi.fn(),
  recordUse: vi.fn(),
}));
vi.mock("@/core/commands", () => ({
  commands: {
    paletteQuery: search,
    fsWarmIndex: warm,
    paletteRecordUse: recordUse,
  },
}));

beforeEach(() => {
  recordUse.mockResolvedValue(null);
  warm.mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

it("shows ranked commands, selects by keyboard, records use, and does not cancel a finished request", async () => {
  search.mockImplementation(async (query, _scope, generation) => ({
    generation,
    rows: query && { mode: "commands", rows: ["build", "inspect"] },
  }));
  const run = vi.fn();
  const onDismiss = vi.fn();
  const ui = render(() => (
    <ShellPalette
      initialMode="commands"
      root="/work"
      env={{ kind: "local" }}
      showHidden
      actions={[
        { id: "inspect", title: "Inspect", group: "Tools", run },
        { id: "build", title: "Build", group: "Tools", run: vi.fn() },
      ]}
      onOpenFile={vi.fn()}
      onDismiss={onDismiss}
    />
  ));
  await vi.dynamicImportSettled();
  await waitFor(() =>
    expect(screen.getAllByRole("option").map((row) => row.textContent)).toEqual(
      ["Build", "Inspect"],
    ),
  );
  const input = await screen.findByRole("combobox");
  fireEvent.keyDown(input, { key: "ArrowUp" });
  flush();
  expect(
    screen
      .getByRole("option", { name: /Inspect/ })
      .getAttribute("aria-selected"),
  ).toBe("true");
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(run).toHaveBeenCalledOnce());
  expect(recordUse).toHaveBeenCalledWith("inspect");
  expect(onDismiss).toHaveBeenCalledOnce();
  ui.unmount();
  expect(search).not.toHaveBeenCalledWith(null, {}, expect.any(Number));
});

it("uses the native file and content modes and forwards the resolved line and column", async () => {
  search.mockImplementation(async (query, _scope, generation) => ({
    generation,
    rows: !query
      ? null
      : query.query.startsWith("#")
        ? {
            mode: "content",
            rows: [
              {
                path: "/work/a.rs",
                rel: "a.rs",
                line: 21,
                text: "struct Workspace",
              },
            ],
          }
        : {
            mode: "files",
            target: { query: query.query ? "a" : "", line: 3, column: 5 },
            rows: [
              {
                path: "/work/a.rs",
                rel: "a.rs",
                name: "a.rs",
                score: 10,
                indices: [0],
              },
            ],
          },
  }));
  const file = vi.fn();
  render(() => (
    <ShellPalette
      initialMode="files"
      root="/work"
      env={{ kind: "local" }}
      showHidden={false}
      actions={[]}
      onOpenFile={file}
      onDismiss={vi.fn()}
    />
  ));
  expect(search).toHaveBeenLastCalledWith(
    { base: "files", query: "", page: "root" },
    {
      root: "/work",
      workspace: { kind: "local" },
      showHidden: false,
    },
    expect.any(Number),
  );
  await vi.dynamicImportSettled();
  await waitFor(() =>
    expect(screen.getByRole("option", { name: /a.*rs/ })).toBeDefined(),
  );
  expect(screen.getByRole("group", { name: "Recent files" })).toBeDefined();
  fireEvent.keyDown(screen.getByRole("combobox"), {
    key: "Enter",
    metaKey: true,
  });
  await waitFor(() =>
    expect(file).toHaveBeenLastCalledWith("/work/a.rs", 3, 5, true),
  );

  const input = await screen.findByRole("combobox");
  fireEvent.input(input, { target: { value: "#Workspace" } });
  await waitFor(() =>
    expect(
      screen.getByRole("option", { name: /struct Workspace/ }),
    ).toBeDefined(),
  );
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() =>
    expect(file).toHaveBeenLastCalledWith(
      "/work/a.rs",
      21,
      undefined,
      undefined,
    ),
  );
  expect(warm.mock.calls).toEqual([
    ["/work", { kind: "local" }, false, "palette-files-warm", false],
    ["/work", { kind: "local" }, false, "palette-files-warm", true],
  ]);
});

it("switches through help to history and inserts the selected command", async () => {
  search.mockImplementation(async (query, _scope, generation) => ({
    generation,
    rows: !query
      ? null
      : query.query === "?"
        ? {
            mode: "help",
            hints: [{ sigil: ">", label: "Search command history" }],
          }
        : query.query === ">"
          ? { mode: "history", rows: ["git status"] }
          : { mode: "commands", rows: [] },
  }));
  const insert = vi.fn();
  const dismiss = vi.fn();
  render(() => (
    <ShellPalette
      initialMode="commands"
      root={null}
      env={{ kind: "local" }}
      showHidden={false}
      actions={[]}
      onOpenFile={vi.fn()}
      insertCommand={insert}
      onDismiss={dismiss}
    />
  ));
  await vi.dynamicImportSettled();
  const input = (await screen.findByRole("combobox")) as HTMLInputElement;
  fireEvent.input(input, { target: { value: "?" } });
  await waitFor(() =>
    expect(
      screen.getByRole("option", { name: /Search command history/ }),
    ).toBeDefined(),
  );
  fireEvent.keyDown(input, { key: "Enter" });
  flush();
  expect(input.value).toBe(">");
  expect(input.placeholder).toBe("Search command history...");
  await waitFor(() =>
    expect(screen.getByRole("option", { name: "git status" })).toBeDefined(),
  );
  fireEvent.keyDown(input, { key: "Enter" });
  expect(dismiss).toHaveBeenCalledOnce();
  await waitFor(() => expect(insert).toHaveBeenCalledWith("git status"));
});

it("skips disabled actions, previews ranked themes, and clears the preview when going back", async () => {
  search.mockImplementation(async (query, _scope, generation) => ({
    generation,
    rows: !query
      ? null
      : query.page === "themes"
        ? { mode: "themes", rows: ["glacier"] }
        : { mode: "commands", rows: ["disabled", "theme.pick"] },
  }));
  const preview = vi.fn();
  const commit = vi.fn();
  const dismiss = vi.fn();
  const run = vi.fn();
  render(() => (
    <ShellPalette
      initialMode="commands"
      root={null}
      env={{ kind: "local" }}
      showHidden={false}
      themes={[{ id: "glacier", name: "Glacier" }]}
      actions={[
        {
          id: "disabled",
          title: "Unavailable",
          group: "View",
          disabledReason: "No terminal",
          run,
        },
        { id: "theme.pick", title: "Color Theme", group: "View", run },
      ]}
      onPreviewTheme={preview}
      onCommitTheme={commit}
      onOpenFile={vi.fn()}
      onDismiss={dismiss}
    />
  ));
  await vi.dynamicImportSettled();
  await waitFor(() =>
    expect(
      screen
        .getByRole("option", { name: /Unavailable.*No terminal/ })
        .hasAttribute("disabled"),
    ).toBe(true),
  );
  const input = await screen.findByRole("combobox");
  expect(
    screen
      .getByRole("option", { name: "Color Theme" })
      .getAttribute("aria-selected"),
  ).toBe("true");
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() =>
    expect(screen.getByRole("option", { name: "Glacier" })).toBeDefined(),
  );
  expect(search).toHaveBeenLastCalledWith(
    expect.objectContaining({
      page: "themes",
      themes: [{ id: "glacier", name: "Glacier" }],
    }),
    expect.anything(),
    expect.any(Number),
  );
  fireEvent.pointerMove(screen.getByRole("option", { name: "Glacier" }));
  await waitFor(() => expect(preview).toHaveBeenLastCalledWith("glacier"));
  fireEvent.keyDown(input, { key: "Escape" });
  flush();
  expect(preview).toHaveBeenLastCalledWith(null);
  expect(dismiss).not.toHaveBeenCalled();
  fireEvent.click(await screen.findByRole("option", { name: "Color Theme" }));
  await waitFor(() =>
    expect(screen.getByRole("option", { name: "Glacier" })).toBeDefined(),
  );
  fireEvent.click(screen.getByRole("option", { name: "Glacier" }));
  expect(commit).toHaveBeenCalledWith("glacier");
  expect(dismiss).toHaveBeenCalledOnce();
  expect(run).not.toHaveBeenCalled();
  expect(recordUse).not.toHaveBeenCalled();
});

it("ignores a superseded response and marks native scalar indices in file names", async () => {
  let resolveOld!: (reply: unknown) => void;
  let originalGeneration = 0;
  search.mockImplementation(async (query, _scope, generation) => {
    if (!query) return { generation, rows: null };
    if (!query.query) {
      originalGeneration = generation;
      return new Promise((resolve) => {
        resolveOld = resolve;
      });
    }
    return {
      generation,
      rows: {
        mode: "files",
        target: { query: "x", line: null, column: null },
        rows: [
          {
            path: "/work/é/x👩‍💻",
            rel: "é/x👩‍💻",
            name: "x👩‍💻",
            indices: [3, 4, 5, 6],
          },
        ],
      },
    };
  });
  const open = vi.fn();
  render(() => (
    <ShellPalette
      initialMode="files"
      root="/work"
      env={{ kind: "local" }}
      showHidden={false}
      actions={[]}
      onOpenFile={open}
      onDismiss={vi.fn()}
    />
  ));
  await vi.dynamicImportSettled();
  const input = await screen.findByRole("combobox");
  fireEvent.input(input, { target: { value: "x" } });
  const match = await screen.findByText("x👩‍💻");
  expect(match.classList.contains("font-semibold")).toBe(true);
  resolveOld({
    generation: originalGeneration,
    rows: {
      mode: "files",
      target: { query: "", line: null, column: null },
      rows: [
        { path: "/work/old.txt", rel: "old.txt", name: "old.txt", indices: [] },
      ],
    },
  });
  await Promise.resolve();
  flush();
  expect(screen.queryByText("old.txt")).toBeNull();
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() =>
    expect(open).toHaveBeenCalledWith(
      "/work/é/x👩‍💻",
      undefined,
      undefined,
      false,
    ),
  );
});

it("keeps file results and option nodes while the next query is pending", async () => {
  const reply = (generation: number, query: string, line: number) => ({
    generation,
    rows: {
      mode: "files",
      target: { query, line, column: null },
      rows: [
        { path: "/work/file.rs", rel: "file.rs", name: "file.rs", indices: [] },
      ],
    },
  });
  let finish = () => {};
  search.mockImplementation(async (query, _scope, generation) => {
    if (!query) return { generation, rows: null };
    if (!query.query) return reply(generation, "", 1);
    return new Promise((resolve) => {
      finish = () => resolve(reply(generation, "file", 12));
    });
  });
  const [mode, setMode] = createSignal<"files" | "content">("files");
  render(() => (
    <ShellPalette
      initialMode={mode()}
      root="/work"
      env={{ kind: "local" }}
      showHidden={false}
      actions={[]}
      onOpenFile={vi.fn()}
      onDismiss={vi.fn()}
    />
  ));
  await vi.dynamicImportSettled();
  const option = await screen.findByRole("option", { name: /file.rs.*:1/ });
  const input = screen.getByRole<HTMLInputElement>("combobox");
  fireEvent.input(input, { target: { value: "file:12" } });
  flush();
  expect(screen.getByRole("option")).toBe(option);
  expect(screen.queryByText("Searching...")).toBeNull();
  finish();
  expect(await screen.findByRole("option", { name: /file.rs.*:12/ })).toBe(
    option,
  );
  setMode("content");
  flush();
  expect(screen.getByRole("combobox")).toBe(input);
  expect(input.value).toBe("#");
  expect(screen.queryByRole("option")).toBeNull();
  setMode("files");
  flush();
  expect(input.value).toBe("");
  expect(screen.getByRole("option")).toBeTruthy();
});

it("cancels a request still running when dismissed", () => {
  search.mockImplementation((query) =>
    query ? new Promise(() => {}) : Promise.resolve({}),
  );
  const view = render(() => (
    <ShellPalette
      initialMode="files"
      root="/work"
      env={{ kind: "local" }}
      showHidden={false}
      actions={[]}
      onOpenFile={vi.fn()}
      onDismiss={vi.fn()}
    />
  ));
  expect(search).toHaveBeenCalledOnce();
  view.unmount();
  expect(search).toHaveBeenLastCalledWith(null, {}, expect.any(Number));
});
it("waits for the current file line before activating with Enter", async () => {
  const file = vi.fn();
  const dismiss = vi.fn();
  const reply = (generation: number, line: number) => ({
    generation,
    rows: {
      mode: "files",
      target: { query: "alpha", line, column: null },
      rows: [
        {
          path: "/work/alpha.txt",
          rel: "alpha.txt",
          name: "alpha.txt",
          indices: [0],
        },
      ],
    },
  });
  let finish = (_reply: ReturnType<typeof reply>) => {};
  const next = new Promise<ReturnType<typeof reply>>((resolve) => {
    finish = resolve;
  });
  let nextGeneration = 0;
  search.mockImplementation((query, _scope, generation) => {
    if (query?.query === "alpha:21") {
      nextGeneration = generation;
      return next;
    }
    return Promise.resolve(reply(generation, 12));
  });
  render(() => (
    <ShellPalette
      initialMode="files"
      actions={[]}
      root="/work"
      env={{ kind: "local" }}
      showHidden
      onOpenFile={file}
      onDismiss={dismiss}
    />
  ));
  await vi.dynamicImportSettled();
  const option = await screen.findByRole("option", { name: /:12/ });
  const input = screen.getByRole("combobox");
  fireEvent.input(input, { target: { value: "alpha:21" } });
  flush();
  expect(screen.getByRole("option", { name: /:12/ })).toBe(option);
  fireEvent.keyDown(input, { key: "Enter" });
  expect(dismiss).not.toHaveBeenCalled();

  finish(reply(nextGeneration, 21));
  await screen.findByRole("option", { name: /:21/ });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(dismiss).toHaveBeenCalledOnce();
  await waitFor(() =>
    expect(file).toHaveBeenCalledExactlyOnceWith(
      "/work/alpha.txt",
      21,
      undefined,
      false,
    ),
  );
});
