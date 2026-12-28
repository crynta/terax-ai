import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { historyOpen, historyPopover } from "../../../block/lib/historyPopover";

const readOnly = new Compartment();
const requests: ((items: string[]) => void)[] = [];
const fetchHistory = vi.fn(
  (_query: string) =>
    new Promise<string[]>((resolve) => requests.push(resolve)),
);
let view: EditorView;

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  Element.prototype.scrollIntoView = vi.fn();
  view = new EditorView({
    parent: document.body,
    extensions: [
      readOnly.of(EditorState.readOnly.of(false)),
      historyPopover(fetchHistory),
    ],
  });
  view.focus();
});

afterEach(() => {
  view.destroy();
  Reflect.deleteProperty(Element.prototype, "scrollIntoView");
  requests.length = 0;
  fetchHistory.mockClear();
  vi.useRealTimers();
});

function key(key: string) {
  return runScopeHandlers(
    view,
    new KeyboardEvent("keydown", { key }),
    "editor",
  );
}

function edit(text: string) {
  view.dispatch({
    changes: { from: 0, to: view.state.doc.length, insert: text },
  });
}

function rows() {
  return Array.from(document.querySelectorAll(".cm-history-item"));
}

async function reply(index: number, ...items: string[]) {
  requests[index](items);
  await Promise.resolve();
}

test("repeated Up shares one lookup and navigation preserves the rows", async () => {
  key("ArrowUp");
  key("ArrowUp");
  expect(fetchHistory).toHaveBeenCalledOnce();
  await reply(0, "git status", "git pull");
  const second = rows()[1];
  key("ArrowUp");
  expect(rows()[1]).toBe(second);
  expect(second.getAttribute("aria-selected")).toBe("true");
  key("ArrowUp");
  expect(second.getAttribute("aria-selected")).toBe("true");
  key("ArrowDown");
  expect(rows()[0].getAttribute("aria-selected")).toBe("true");
  key("ArrowDown");
  expect(historyOpen(view.state)).toBe(false);
});

test("refiltering with the same first match shows exactly what a click inserts", async () => {
  key("ArrowUp");
  await reply(0, "git status", "git pull");
  const old = rows()[1];
  edit("s");
  vi.advanceTimersByTime(60);
  await reply(1, "git status", "git show");
  const current = rows()[1];
  expect(current.textContent).toBe("git show");
  old.dispatchEvent(new MouseEvent("mousedown"));
  current.dispatchEvent(new MouseEvent("mousedown", { button: 2 }));
  expect(view.state.doc.toString()).toBe("s");
  current.dispatchEvent(new MouseEvent("mousedown"));
  expect(view.state.doc.toString()).toBe("git show");
});

test("late results cannot replace a newer query or its keyboard selection", async () => {
  key("ArrowUp");
  await reply(0, "git status");
  edit("s");
  vi.advanceTimersByTime(60);
  edit("sh");
  vi.advanceTimersByTime(60);
  expect(fetchHistory.mock.calls.map(([query]) => query)).toEqual([
    "",
    "s",
    "sh",
  ]);
  await reply(2, "git show", "sh test");
  key("ArrowUp");
  await reply(1, "git status");
  expect(key("Enter")).toBe(true);
  expect(view.state.doc.toString()).toBe("sh test");
});

test("reopening the same query ignores the canceled response", async () => {
  key("ArrowUp");
  key("Escape");
  key("ArrowUp");
  await reply(1);
  await reply(0, "git status");
  expect(historyOpen(view.state)).toBe(false);
  expect(key("Enter")).toBe(false);
});

test.each(["Escape", "Enter", "ArrowDown", "blur", "readOnly"])(
  "%s dismisses an outstanding lookup",
  async (action) => {
    key("ArrowUp");
    if (action === "blur") {
      view.contentDOM.blur();
      vi.advanceTimersByTime(15);
    } else if (action === "readOnly") {
      view.dispatch({
        effects: readOnly.reconfigure(EditorState.readOnly.of(true)),
      });
    } else {
      expect(key(action)).toBe(true);
    }
    await reply(0, "git status");
    expect(historyOpen(view.state)).toBe(false);
    expect(view.state.doc.length).toBe(0);
  },
);

test("Enter during refilter keeps the draft and cancels the timer", async () => {
  key("ArrowUp");
  await reply(0, "git status");
  edit("pull");
  expect(key("Enter")).toBe(true);
  vi.advanceTimersByTime(100);
  expect(view.state.doc.toString()).toBe("pull");
  expect(fetchHistory).toHaveBeenCalledOnce();
});

test("destroy cancels a debounced refilter", async () => {
  key("ArrowUp");
  await reply(0, "git status");
  edit("pull");
  view.destroy();
  vi.advanceTimersByTime(100);
  expect(fetchHistory).toHaveBeenCalledOnce();
});

test("multiline entries position the caret after normalized line breaks", async () => {
  key("ArrowUp");
  await reply(0, "echo a\r\necho b");
  expect(key("Enter")).toBe(true);
  expect(view.state.doc.toString()).toBe("echo a\necho b");
  expect(view.state.selection.main.head).toBe(view.state.doc.length);
});
