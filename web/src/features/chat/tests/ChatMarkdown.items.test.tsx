import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { ChatMarkdown } from "../ChatMarkdown";

const openUrl = vi.hoisted(() => vi.fn(async (_: string) => {}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl }));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const TEXT =
  "Merge #17, **or #18**?\n\n`#19` and [see #20](https://github.com/a/b/pull/20)";

it("makes numbers buttons once the repository is known, but not in code or links", () => {
  const number = vi.fn();
  const [known, setKnown] = createSignal(false);
  render(() => (
    <ChatMarkdown
      text={TEXT}
      items={{
        link: async () => false,
        get number() {
          return known() ? number : undefined;
        },
      }}
    />
  ));
  expect(screen.queryAllByRole("button")).toHaveLength(0);
  const before = document.body.textContent;
  setKnown(true);
  flush();
  expect(document.body.textContent).toBe(before);
  const names = screen.getAllByRole("button").map((b) => b.textContent);
  expect(names).toEqual(["#17", "#18"]);
  fireEvent.click(screen.getByText("#18"));
  expect(number).toHaveBeenCalledWith(18);
});

it("opens a link here when it can, and in the browser otherwise", async () => {
  const link = vi.fn(async (address: string) => address.includes("/pull/"));
  render(() => (
    <ChatMarkdown
      text={"[one](https://github.com/a/b/pull/20) [two](https://a.dev/)"}
      items={{ link }}
    />
  ));
  fireEvent.click(screen.getByText("one"));
  fireEvent.click(screen.getByText("two"));
  await waitFor(() => expect(openUrl).toHaveBeenCalledOnce());
  expect(link).toHaveBeenCalledTimes(2);
  expect(openUrl).toHaveBeenCalledWith("https://a.dev/");
});

it("stays plain text where nothing can open", () => {
  render(() => <ChatMarkdown text={TEXT} />);
  expect(screen.queryAllByRole("button")).toHaveLength(0);
  expect(document.body.textContent).toContain("Merge #17, or #18?");
});
