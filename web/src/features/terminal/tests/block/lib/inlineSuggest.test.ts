import { Compartment, EditorSelection, EditorState } from "@codemirror/state";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { historyPopover } from "../../../block/lib/historyPopover";
import { inlineSuggestion } from "../../../block/lib/inlineSuggest";

const editable = new Compartment();
const requests: ((value: string | null) => void)[] = [];
let view: EditorView;

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  view = new EditorView({
    parent: document.body,
    extensions: [
      EditorState.allowMultipleSelections.of(true),
      editable.of(EditorState.readOnly.of(false)),
      inlineSuggestion(() => new Promise((resolve) => requests.push(resolve))),
      historyPopover(async () => ["git show"]),
    ],
  });
});

afterEach(() => {
  view.destroy();
  requests.length = 0;
  vi.useRealTimers();
});

function type(text: string) {
  view.dispatch({
    changes: { from: 0, to: view.state.doc.length, insert: text },
    selection: { anchor: text.length },
  });
  vi.advanceTimersByTime(70);
}

async function reply(index: number, value: string | null) {
  requests[index](value);
  await Promise.resolve();
}

const ghost = () => view.dom.querySelector(".cm-ghost")?.textContent;
const press = (key: string) =>
  runScopeHandlers(view, new KeyboardEvent("keydown", { key }), "editor");

it.each(["ArrowRight", "End"])(
  "leaves multiple selections alone on %s",
  async (key) => {
    type("git");
    await reply(0, "git status");
    expect(ghost()).toBe(" status");
    const selection = EditorSelection.create(
      [EditorSelection.range(1, 0), EditorSelection.cursor(3)],
      1,
    );
    view.dispatch({ selection });
    expect(ghost()).toBeUndefined();
    expect(press(key)).toBe(false);
    expect(view.state.selection.eq(selection)).toBe(true);
    expect(view.state.doc.toString()).toBe("git");
  },
);

it("discards a visible suggestion when the prompt becomes read-only", async () => {
  type("git");
  await reply(0, "git status");
  view.dispatch({
    effects: editable.reconfigure(EditorState.readOnly.of(true)),
  });
  expect(ghost()).toBeUndefined();
  expect(press("ArrowRight")).toBe(false);
  expect(view.state.doc.toString()).toBe("git");
});

it("ignores an earlier reply for the same text after an intervening edit", async () => {
  type("git");
  type("git s");
  type("git");
  await reply(2, "git log");
  await reply(0, "git status");
  expect(ghost()).toBe(" log");
  expect(press("End")).toBe(true);
  expect(view.state.doc.toString()).toBe("git log");
});

it("keeps a matching suffix while typing and clears it on a miss", async () => {
  type("git");
  await reply(0, "git status");
  type("git s");
  expect(ghost()).toBe("tatus");
  await reply(1, null);
  expect(ghost()).toBeUndefined();
});

it("defers suggestions while the history picker owns the draft", async () => {
  Element.prototype.scrollIntoView = vi.fn();
  try {
    view.focus();
    type("git");
    await reply(0, "git status");
    expect(press("ArrowUp")).toBe(true);
    await Promise.resolve();
    expect(ghost()).toBeUndefined();
    expect(press("ArrowRight")).toBe(false);
    type("git s");
    await Promise.resolve();
    expect(requests).toHaveLength(1);
    expect(press("Escape")).toBe(true);
    vi.advanceTimersByTime(70);
    await reply(1, "git status");
    expect(ghost()).toBe("tatus");
  } finally {
    Reflect.deleteProperty(Element.prototype, "scrollIntoView");
  }
});

it("accepts multiline commands with normalized line endings", async () => {
  type("echo");
  await reply(0, "echo a\r\necho b");
  expect(press("ArrowRight")).toBe(true);
  expect(view.state.doc.toString()).toBe("echo a\necho b");
  expect(view.state.selection.main.head).toBe(view.state.doc.length);
});

it("does not dispatch an in-flight suggestion into a destroyed editor", async () => {
  type("git");
  view.destroy();
  const dispatch = vi.spyOn(view, "dispatch");
  await reply(0, "git status");
  expect(dispatch).not.toHaveBeenCalled();
});
