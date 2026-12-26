import { ShellPalette } from "@/features/palette/ShellPalette";
import { closeReview, reviewTarget } from "@/features/review/open";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({
  paletteQuery: vi.fn(),
  fsWarmIndex: vi.fn(),
  paletteRecordUse: vi.fn(),
  githubRepository: vi.fn(),
  githubItem: vi.fn(),
  githubSearch: vi.fn(),
}));
vi.mock("@/core/commands", () => ({ commands: native }));

const repo = { host: "github.com", owner: "ada", name: "harbor" };
let folder = "";
let count = 0;
const onDismiss = vi.fn();

async function open(query: string) {
  render(() => (
    <ShellPalette
      initialMode="commands"
      root={folder}
      folder={folder}
      env={{ kind: "local" }}
      showHidden
      actions={[{ id: "build", title: "Build", group: "Tools", run: vi.fn() }]}
      onOpenFile={vi.fn()}
      onDismiss={onDismiss}
    />
  ));
  const input = await screen.findByRole("combobox");
  fireEvent.input(input, { target: { value: query } });
  flush();
  return input;
}
const options = () =>
  screen.queryAllByRole("option").map((row) => row.textContent);

beforeEach(() => {
  vi.resetAllMocks();
  folder = `/work/${++count}`;
  native.fsWarmIndex.mockResolvedValue(null);
  native.paletteRecordUse.mockResolvedValue(null);
  native.githubRepository.mockResolvedValue({ ...repo, name: `h${count}` });
  native.paletteQuery.mockImplementation(async (query, _scope, generation) => ({
    generation,
    rows:
      query && !query.query.startsWith("#")
        ? { mode: "commands", rows: ["build"] }
        : query && { mode: "content", rows: [] },
  }));
});
afterEach(() => {
  cleanup();
  closeReview();
  flush();
});

it("opens a number with Enter before its title is known", async () => {
  native.githubItem.mockReturnValue(new Promise(() => {}));
  const input = await open("#1731");
  await waitFor(() => expect(options()[0]).toContain("#1731"));
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() =>
    expect(reviewTarget()).toMatchObject({ folder, item: { number: 1731 } }),
  );
  expect(onDismiss).toHaveBeenCalled();
});

it("shows the title of a number, and nothing for one that does not exist", async () => {
  native.githubItem.mockImplementation(async (_: unknown, number: number) => {
    if (number > 100) throw { kind: "notFound" };
    return { title: "Keep the cart", state: "open", pull: { head: "fix" } };
  });
  const input = await open("#17");
  await screen.findByText("Keep the cart");
  fireEvent.input(input, { target: { value: "#170" } });
  flush();
  await waitFor(() => expect(native.githubItem).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(screen.queryByText("GitHub")).toBeNull());
});

it("asks once for the words typed last and puts what it finds below", async () => {
  native.githubSearch.mockResolvedValue([
    { number: 5, title: "Build faster", state: "open", branch: null },
  ]);
  const input = await open("bui");
  fireEvent.input(input, { target: { value: "build" } });
  flush();
  await screen.findByText("Build faster");
  expect(native.githubSearch).toHaveBeenCalledOnce();
  expect(native.githubSearch.mock.calls[0][1]).toBe("build");
  expect(options()[0]).toContain("Build");
  expect(options().at(-1)).toContain("#5");
});

it("asks nothing where the folder has no repository on GitHub", async () => {
  native.githubRepository.mockRejectedValue({ kind: "notGithub" });
  await open("#17");
  await waitFor(() => expect(native.githubRepository).toHaveBeenCalled());
  await new Promise((done) => setTimeout(done, 350));
  expect(native.githubItem).not.toHaveBeenCalled();
  expect(screen.queryByText("GitHub")).toBeNull();
});
