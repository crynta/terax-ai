import { cancelPaletteQuery, queryPalette } from "@/features/palette/query";
import { expect, it, vi } from "vitest";

const search = vi.hoisted(() => vi.fn());
vi.mock("@/core/commands", () => ({ commands: { paletteQuery: search } }));

it("sends ranking metadata only, including disabled, space and tab actions", async () => {
  const action = {
    id: "tab.2",
    title: "Terminal",
    group: "Tabs",
    run: vi.fn(),
  };
  const disabled = { ...action, id: "tab.1", disabledReason: "Current tab" };
  const space = { id: "spaces.switch.1", title: "Docs", group: "Spaces" };
  search.mockImplementation(async (_query, _scope, generation) => ({
    generation,
    rows: { mode: "commands", rows: [action.id, space.id] },
  }));
  const rows = await queryPalette(
    {
      query: "",
      commands: [action, disabled, space],
    },
    {},
  );
  expect(search.mock.lastCall?.[0].commands).toEqual([
    { id: action.id, title: "Terminal", group: "Tabs" },
    { id: disabled.id, title: "Terminal", group: "Tabs" },
    space,
  ]);
  expect(rows).toEqual({ mode: "commands", rows: [action.id, space.id] });
});

it("drops results from an old root and errors delivered after closing", async () => {
  let resolveOld!: (value: unknown) => void;
  search.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        resolveOld = resolve;
      }),
  );
  const old = queryPalette({ query: "/file" }, { root: "/old" });
  const oldGeneration = search.mock.lastCall?.[2];
  let rejectNew!: (error: Error) => void;
  search.mockImplementationOnce(
    () =>
      new Promise((_, reject) => {
        rejectNew = reject;
      }),
  );
  const newer = queryPalette({ query: "/file" }, { root: "/new" });
  resolveOld({ generation: oldGeneration, rows: { mode: "files", rows: [] } });
  expect(await old).toBeNull();
  search.mockResolvedValueOnce(null);
  await cancelPaletteQuery();
  expect(search.mock.lastCall?.[0]).toBeNull();
  rejectNew(new Error("stale walk"));
  expect(await newer).toBeNull();
});
