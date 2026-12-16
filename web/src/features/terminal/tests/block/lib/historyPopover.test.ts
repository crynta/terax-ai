import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { historyPopover } from "../../../block/lib/historyPopover";

let view: EditorView | undefined;

beforeEach(() => {
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(() => {
  view?.destroy();
  view = undefined;
  vi.useRealTimers();
});

function selected(): string | undefined {
  const row = view?.dom.querySelector(".cm-history-item[aria-selected='true']");
  return row?.textContent ?? undefined;
}

function press(key: string) {
  view?.contentDOM.dispatchEvent(
    new KeyboardEvent("keydown", { key, bubbles: true }),
  );
}

async function openHistory(items: string[]) {
  view = new EditorView({
    state: EditorState.create({
      doc: "",
      extensions: [...historyPopover(async () => items)],
    }),
  });
  press("ArrowUp");
  await vi.waitFor(() => expect(selected()).toBe(items[0]));
}

test("ArrowUp walks the recency-ranked history from newest to oldest", async () => {
  await openHistory(["alpha", "beta", "gamma"]);

  press("ArrowUp");
  expect(selected()).toBe("beta");
  press("ArrowUp");
  expect(selected()).toBe("gamma");
  press("ArrowUp");
  expect(selected()).toBe("gamma");

  press("ArrowDown");
  expect(selected()).toBe("beta");
  press("ArrowDown");
  expect(selected()).toBe("alpha");
});
