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
import { openItemLink } from "../door";
import { PullBadge } from "../PullBadge";
import { PullSection } from "../PullSection";

const native = vi.hoisted(() => ({
  githubRepository: vi.fn(),
  githubMine: vi.fn(),
  githubSearch: vi.fn(),
}));
const copy = vi.hoisted(() => vi.fn(async () => {}));
vi.mock("@/core/commands", () => ({ commands: native }));
vi.mock("@/core/textClipboard", () => ({ writeClipboardText: copy }));
vi.mock("@/ui/toast", () => ({ toast: vi.fn() }));

let folder = "";
let repo = { host: "github.com", owner: "ada", name: "" };
let count = 0;
const rows = (many: number) =>
  Array.from({ length: many }, (_, at) => ({
    number: 50 - at,
    title: `Change ${50 - at}`,
    state: "open",
    branch: `fix/${50 - at}`,
    checks: at ? "passed" : "failed",
  }));

beforeEach(() => {
  vi.clearAllMocks();
  folder = `/work/${++count}`;
  repo = { ...repo, name: `r${count}` };
  native.githubRepository.mockResolvedValue(repo);
  native.githubMine.mockResolvedValue(rows(6));
});
afterEach(() => {
  cleanup();
  closeReview();
  flush();
});

it("lists the newest few and opens one in the panel", async () => {
  render(() => <PullSection folder={folder} shown />);
  await screen.findByText("Change 50");
  expect(screen.queryByText("Change 46")).toBeNull();
  fireEvent.click(screen.getByText("Show 2 more"));
  flush();
  fireEvent.click(screen.getByText("Change 45"));
  flush();
  expect(reviewTarget()).toMatchObject({ folder, item: { repo, number: 45 } });
});

it("is not there without GitHub", async () => {
  native.githubRepository.mockRejectedValue({ kind: "notGithub" });
  const ui = render(() => <PullSection folder={folder} shown />);
  await waitFor(() => expect(native.githubRepository).toHaveBeenCalled());
  await Promise.resolve();
  flush();
  expect(ui.container.textContent).toBe("");
});

it("finds any pull request or issue and opens the first with Enter", async () => {
  native.githubMine.mockResolvedValue([]);
  native.githubSearch.mockResolvedValue([
    { number: 7, title: "Line spacing", state: "open", branch: null },
  ]);
  render(() => <PullSection folder={folder} shown />);
  const name = "Search pull requests and issues";
  fireEvent.click(await screen.findByRole("button", { name }));
  flush();
  const field = screen.getByRole("textbox", { name });
  fireEvent.input(field, { target: { value: "spacing" } });
  flush();
  await screen.findByText("Line spacing");
  expect(native.githubSearch).toHaveBeenCalledWith(repo, "spacing");
  fireEvent.keyDown(field, { key: "Enter" });
  flush();
  expect(reviewTarget()?.item?.number).toBe(7);
  fireEvent.keyDown(field, { key: "Escape" });
  flush();
  expect(screen.queryByText("Line spacing")).toBeNull();
  expect(screen.queryByRole("textbox", { name })).toBeNull();
});

it("asks nothing while it is not on screen", async () => {
  render(() => <PullSection folder={folder} shown={false} />);
  flush();
  await new Promise((done) => setTimeout(done, 20));
  expect(native.githubRepository).not.toHaveBeenCalled();
});

it("gives the command to sign in", async () => {
  native.githubRepository.mockRejectedValue({
    kind: "signedOut",
    host: "git.acme.dev",
  });
  render(() => <PullSection folder={folder} shown />);
  fireEvent.click(await screen.findByText("Sign in"));
  expect(copy).toHaveBeenCalledWith("gh auth login --hostname git.acme.dev");
});

it("marks a branch with its pull request, and asks once for many rows", async () => {
  const onRow = vi.fn();
  render(() => (
    // biome-ignore lint/a11y: Stands for the row around it.
    <div onClick={onRow}>
      <PullBadge folder={folder} branch="fix/49" />
      <PullBadge folder={folder} branch="fix/48" />
      <PullBadge folder={folder} branch="main" />
    </div>
  ));
  fireEvent.click(await screen.findByText("#49"));
  flush();
  expect(onRow).not.toHaveBeenCalled();
  expect(reviewTarget()?.item?.number).toBe(49);
  expect(document.querySelectorAll(".gh-badge")).toHaveLength(2);
  expect(native.githubMine).toHaveBeenCalledOnce();
  expect(native.githubRepository).toHaveBeenCalledOnce();
});

it("opens links here only where gh can read them", async () => {
  const link = "https://github.com/ada/other/pull/9";
  expect(await openItemLink("https://github.com/ada/other", folder)).toBe(
    false,
  );
  expect(await openItemLink("https://git.acme.dev/a/b/pull/9", folder)).toBe(
    false,
  );
  expect(reviewTarget()).toBeUndefined();
  expect(await openItemLink(link, folder)).toBe(true);
  flush();
  expect(reviewTarget()?.item).toMatchObject({ number: 9 });
  closeReview();
  flush();
  native.githubRepository.mockRejectedValue({ kind: "noGh" });
  expect(await openItemLink(link, `${folder}/none`)).toBe(false);
  expect(reviewTarget()).toBeUndefined();
});
