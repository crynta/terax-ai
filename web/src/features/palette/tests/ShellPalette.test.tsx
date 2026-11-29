import { ShellPalette } from "@/features/palette/ShellPalette";
import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const { search, recordUse, recent } = vi.hoisted(() => ({
  search: vi.fn(),
  recordUse: vi.fn(),
  recent: vi.fn(),
}));
vi.mock("@/core/commands", () => ({
  commands: {
    paletteQuery: search,
    paletteRecordUse: recordUse,
    paletteRecordRecentFile: recent,
  },
}));

beforeEach(() => {
  Object.defineProperties(HTMLDialogElement.prototype, {
    showModal: {
      configurable: true,
      value(this: HTMLDialogElement) {
        this.setAttribute("open", "");
      },
    },
    close: {
      configurable: true,
      value(this: HTMLDialogElement) {
        this.removeAttribute("open");
      },
    },
  });
  recordUse.mockResolvedValue(null);
  recent.mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
  vi.resetAllMocks();
});

it("shows ranked commands, selects by keyboard, records use, and cancels on dismissal", async () => {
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
  await waitFor(() =>
    expect(ui.getAllByRole("option").map((row) => row.textContent)).toEqual([
      "BuildTools",
      "InspectTools",
    ]),
  );
  const input = ui.getByRole("combobox");
  fireEvent.keyDown(input, { key: "ArrowDown" });
  flush();
  expect(
    ui.getByRole("option", { name: /Inspect/ }).getAttribute("aria-selected"),
  ).toBe("true");
  fireEvent.keyDown(input, { key: "Enter" });
  expect(run).toHaveBeenCalledOnce();
  expect(recordUse).toHaveBeenCalledWith("inspect");
  expect(onDismiss).toHaveBeenCalledOnce();
  ui.unmount();
  expect(search).toHaveBeenLastCalledWith(null, {}, expect.any(Number));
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
            target: { query: "a", line: 3, column: 5 },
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
  const ui = render(() => (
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
    { base: "files", query: "", commands: [] },
    {
      root: "/work",
      workspace: { kind: "local" },
      showHidden: false,
    },
    expect.any(Number),
  );
  await waitFor(() =>
    expect(ui.getByRole("option", { name: "a.rs" })).toBeDefined(),
  );
  fireEvent.click(ui.getByRole("option", { name: "a.rs" }));
  expect(file).toHaveBeenLastCalledWith("/work/a.rs", 3, 5);

  const input = ui.getByRole("combobox");
  fireEvent.input(input, { target: { value: "#Workspace" } });
  await waitFor(() =>
    expect(ui.getByRole("option", { name: /struct Workspace/ })).toBeDefined(),
  );
  fireEvent.keyDown(input, { key: "Enter" });
  expect(file).toHaveBeenLastCalledWith("/work/a.rs", 21, undefined);
  expect(recent).toHaveBeenCalledWith("/work", "/work/a.rs", { kind: "local" });
});
