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
import ItemView from "../ItemView";
import { check, files, item, pull, repo } from "./data";

const native = vi.hoisted(() => ({
  githubRepository: vi.fn(),
  githubItem: vi.fn(),
  githubFiles: vi.fn(),
  githubMine: vi.fn(),
  githubMerge: vi.fn(),
}));
const host = vi.hoisted(() => ({
  toast: vi.fn(),
  copy: vi.fn(async () => {}),
  browse: vi.fn(async () => {}),
}));
vi.mock("@/core/commands", () => ({ commands: native }));
vi.mock("@/core/textClipboard", () => ({ writeClipboardText: host.copy }));
vi.mock("@/core/external-link", () => ({ openExternalUrl: host.browse }));
vi.mock("@/ui/toast", () => ({ toast: host.toast }));

let number = 100;
const onClose = vi.fn();
const onLeave = vi.fn();

function open(folder = "/work/harbor") {
  return render(() => (
    <ItemView
      item={{ repo, number }}
      target={{ folder, follow: false, focus: true }}
      narrow={false}
      shortcut="⇧⌘R"
      onLeave={onLeave}
      onClose={onClose}
    />
  ));
}
const button = (name: string | RegExp) => screen.findByRole("button", { name });
const press = async (name: string | RegExp) => {
  fireEvent.click(await button(name));
  flush();
};

beforeEach(() => {
  // Every test has its own number, for what was read before stays known.
  number += 1;
  localStorage.clear();
  vi.clearAllMocks();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(900);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1200);
  native.githubRepository.mockResolvedValue(repo);
  native.githubItem.mockImplementation(async () => item({ number }));
  native.githubFiles.mockImplementation(async () => files());
  native.githubMine.mockResolvedValue([]);
  native.githubMerge.mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  closeReview();
  flush();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it("shows what a pull request is and its files", async () => {
  open();
  await screen.findByRole("heading", { name: "Keep the cart" });
  await screen.findByText("cart.ts");
  const text = document.body.textContent;
  for (const part of [
    "Open",
    "grace, 2 days ago",
    "fix/cart",
    "Ready to merge",
  ])
    expect(text).toContain(part);
  expect(text).toContain("1 check passed");
  expect(native.githubFiles).toHaveBeenCalledWith(repo, number, "b1", "h1");
});

it("shows the last answer at once and brings it up to date", async () => {
  const first = open();
  await screen.findByText("cart.ts");
  first.unmount();
  vi.setSystemTime(Date.now() + 60_000);
  let answer = (_: unknown) => {};
  native.githubItem.mockReturnValue(new Promise((done) => (answer = done)));
  open();
  flush();
  expect(screen.getByText("Keep the cart")).toBeTruthy();
  expect(screen.getByText("cart.ts")).toBeTruthy();
  answer(item({ number, state: "merged", pull: pull({ mergeable: "no" }) }));
  await screen.findByText("Merged");
  expect(native.githubFiles).toHaveBeenCalledOnce();
});

it("looks again when commits arrive between two reads", async () => {
  native.githubFiles.mockRejectedValueOnce({ kind: "moved" });
  native.githubItem
    .mockResolvedValueOnce(item({ number }))
    .mockResolvedValue(item({ number, pull: pull({ headSha: "h2" }) }));
  open();
  await screen.findByText("cart.ts");
  expect(native.githubFiles).toHaveBeenLastCalledWith(repo, number, "b1", "h2");
});

it("unfolds the checks that failed or still run", async () => {
  const list = [
    check("windows", "failed"),
    check("linux", "running"),
    check("mac", "passed"),
  ];
  native.githubItem.mockResolvedValue(
    item({
      number,
      pull: pull({ checks: { state: "failed", list, cut: false } }),
    }),
  );
  open();
  await press("1 of 3 checks failed");
  expect(screen.queryByText("mac")).toBeNull();
  await screen.findByText("linux");
  await press(/windows/);
  expect(host.browse).toHaveBeenCalledWith("https://github.com/run/windows");
});

it("merges only after a question, and exactly the commit on screen", async () => {
  open();
  await press("Merge…");
  await screen.findByText(`Merge #${number} into main?`);
  expect(native.githubMerge).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("radio", { name: "Rebase and merge" }));
  flush();
  native.githubItem.mockResolvedValue(item({ number, state: "merged" }));
  await press("Merge");
  await waitFor(() =>
    expect(host.toast).toHaveBeenCalledWith(`Merged #${number}`),
  );
  expect(native.githubMerge.mock.calls).toEqual([
    [repo, number, "rebase", "h1"],
  ]);
});

it("does not merge commits that came while the question was open", async () => {
  open();
  await press("Merge…");
  native.githubItem.mockResolvedValue(
    item({ number, pull: pull({ headSha: "h2" }) }),
  );
  vi.setSystemTime(Date.now() + 60_000);
  fireEvent.focus(window);
  await waitFor(() => expect(native.githubFiles).toHaveBeenCalledTimes(2));
  native.githubMerge.mockRejectedValue({ kind: "moved" });
  await press("Merge");
  await screen.findByText("New commits arrived. Look at them first.");
  expect(native.githubMerge.mock.calls[0][3]).toBe("h1");
});

it("offers no merge while the files of the newest commit are missing", async () => {
  const first = open();
  await button("Merge…");
  first.unmount();
  vi.setSystemTime(Date.now() + 60_000);
  native.githubItem.mockResolvedValue(
    item({ number, title: "Newer", pull: pull({ headSha: "h2" }) }),
  );
  native.githubFiles.mockReturnValue(new Promise(() => {}));
  open();
  await screen.findByText("Newer");
  expect(screen.queryByRole("button", { name: "Merge…" })).toBeNull();
});

it.each([
  ["blocked", { mergeable: "blocked" as const }],
  ["in conflict", { mergeable: "conflicts" as const }],
  ["not theirs to merge", { allowed: false }],
])("offers no merge when it is %s", async (_, extra) => {
  native.githubItem.mockResolvedValue(item({ number, pull: pull(extra) }));
  open();
  await screen.findByText("cart.ts");
  expect(screen.queryByRole("button", { name: "Merge…" })).toBeNull();
});

it("shows an issue with its comments and no files", async () => {
  native.githubItem.mockResolvedValue(
    item({
      number,
      pull: null,
      state: "closed",
      body: "It <b>breaks</b>, see #3",
      earlier: 2,
      comments: [
        {
          author: "linus",
          at: new Date().toISOString(),
          body: "**Same** here",
        },
      ],
    }),
  );
  open();
  await screen.findByText("Same");
  await screen.findByText("linus");
  await button("2 earlier comments on GitHub");
  expect(document.body.textContent).not.toContain("<b>");
  expect(native.githubFiles).not.toHaveBeenCalled();
  // A number inside leads on in the same place.
  await press("#3");
  expect(reviewTarget()).toMatchObject({
    folder: "/work/harbor",
    item: { repo, number: 3 },
  });
});

it.each([
  [{ kind: "noGh" }, "GitHub's gh is not installed", "Get gh"],
  [
    { kind: "signedOut", host: "github.com" },
    "Not signed in to github.com",
    "Copy sign-in command",
  ],
  [{ kind: "offline" }, "GitHub cannot be reached", "Try again"],
])(
  "says what is wrong and offers the way out: %o",
  async (problem, text, fix) => {
    native.githubItem.mockRejectedValue(problem);
    open();
    await screen.findByText(text);
    await press(fix);
    if (fix === "Get gh")
      expect(host.browse).toHaveBeenCalledWith("https://cli.github.com");
    if (fix === "Copy sign-in command")
      expect(host.copy).toHaveBeenCalledWith(
        "gh auth login --hostname github.com",
      );
    if (fix === "Try again")
      await waitFor(() => expect(native.githubItem).toHaveBeenCalledTimes(2));
  },
);

it("asks again while checks run, and not once they are done", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
  const checks = {
    state: "running" as const,
    list: [check("a", "running")],
    cut: false,
  };
  native.githubItem.mockResolvedValueOnce(
    item({ number, pull: pull({ checks }) }),
  );
  open();
  await vi.advanceTimersByTimeAsync(100);
  flush();
  expect(native.githubItem).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(20_000);
  flush();
  expect(native.githubItem).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(120_000);
  expect(native.githubItem).toHaveBeenCalledTimes(2);
});

it("goes back to the changes, and Escape to the terminal", async () => {
  open();
  await press("Back to the changes here");
  expect(reviewTarget()).toMatchObject({ folder: "/work/harbor" });
  expect(reviewTarget()?.item).toBeUndefined();
  fireEvent.keyDown(document.querySelector(".rv-body") as Element, {
    key: "Escape",
  });
  expect(onLeave).toHaveBeenCalledOnce();
  expect(onClose).not.toHaveBeenCalled();
});
