import { editorSearchTarget } from "@/features/editor/EditorSearchPanel";
import type { KeyBinding } from "@/core/commands";
import { installShortcuts, shellShortcutDisabled } from "@/features/shortcuts";
import { undo } from "@codemirror/commands";
import {
  getSearchQuery,
  SearchQuery,
  searchPanelOpen,
} from "@codemirror/search";
import { EditorView } from "@codemirror/view";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { CodeEditor } from "../CodeEditor";
import { mockEditorRange } from "./mockEditorRange";

vi.mock("@/core/fonts", () => ({ detectMonoFontFamily: () => "monospace" }));

beforeEach(mockEditorRange);

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function findSetup(content: string, initiallyReadOnly = false) {
  const [readOnly, setReadOnly] = createSignal(initiallyReadOnly);
  const onChange = vi.fn();
  const [binding, setBinding] = createSignal<KeyBinding[]>();
  const ui = render(() => {
    let active: EditorView | null = null;
    const target = editorSearchTarget(() => active);
    installShortcuts({
      user: () => ({ "search.focus": binding() }),
      allowCtrlF: () => !!active,
      handlers: () => ({ "search.focus": target.open }),
      isDisabled: (id, event) =>
        shellShortcutDisabled(id, event, { activeTab: null }),
    });
    return (
      <CodeEditor
        path="/tmp/notes.txt"
        onViewChange={(editor) => {
          active = editor;
        }}
        content={content}
        size={content.length}
        readOnly={readOnly()}
        syntax={false}
        onChange={onChange}
      />
    );
  });
  const host = ui.container.querySelector<HTMLElement>(".cm-content");
  const view = host && EditorView.findFromDOM(host);
  if (!view) throw new Error("Missing editor");
  const open = () => {
    view.focus();
    const event = new KeyboardEvent("keydown", {
      bubbles: true,
      cancelable: true,
      ctrlKey: true,
      code: "KeyF",
      key: "f",
      keyCode: 70,
    });
    view.contentDOM.dispatchEvent(event);
    flush();
    expect(event.defaultPrevented).toBe(true);
    return ui.getByRole<HTMLInputElement>("textbox", { name: "Find" });
  };
  const button = (name: string) =>
    ui.getByRole<HTMLButtonElement>("button", { name });
  const status = () =>
    ui.getByRole("status", { name: "Search matches" }).textContent;
  return { view, ui, button, status, open, onChange, setReadOnly, setBinding };
}

test("the editor respects disabled and remapped Find shortcuts", () => {
  const { view, ui, setBinding } = findSetup("one two");
  view.focus();
  const press = (key: string) => {
    fireEvent.keyDown(view.contentDOM, {
      ctrlKey: true,
      key,
      code: `Key${key.toUpperCase()}`,
    });
    flush();
  };
  setBinding([]);
  flush();
  press("f");
  expect(searchPanelOpen(view.state)).toBe(false);
  setBinding([{ ctrl: true, key: "j" }]);
  flush();
  press("f");
  expect(searchPanelOpen(view.state)).toBe(false);
  press("j");
  expect(ui.getByRole("textbox", { name: "Find" })).toBe(
    document.activeElement,
  );
});

test("reopening Find picks up a new selection without mounting a second bar", () => {
  const { view, open } = findSetup("one two two");
  view.dispatch({ selection: { anchor: 0, head: 3 } });
  const field = open();
  expect(field.value).toBe("one");
  view.dispatch({ selection: { anchor: 4, head: 7 } });
  expect(open()).toBe(field);
  expect(field.value).toBe("two");
});

test("Ctrl+F and the pane action share one focused bar with live selection and keyboard navigation", () => {
  const { view, ui, button, status, open } = findSetup("zero Find find Finder");
  view.dispatch({ selection: { anchor: 5, head: 9 } });
  const input = open();
  expect(ui.container.querySelector(".cm-panel.cm-search")).toBeNull();
  expect(input.value).toBe("Find");
  expect(input.autocomplete).toBe("off");
  expect(input.getAttribute("spellcheck")).toBe("false");
  expect(document.activeElement).toBe(input);
  expect(input.selectionEnd).toBe(4);
  expect(status()).toBe("1 of 3");
  fireEvent.input(input, { target: { value: "F" } });
  fireEvent.input(input, { target: { value: "Fi" } });
  flush();
  expect(view.state.selection.main).toMatchObject({ from: 5, to: 7 });
  expect(status()).toBe("1 of 3");
  fireEvent.keyDown(input, { key: "Enter" });
  flush();
  expect(status()).toBe("2 of 3");
  fireEvent.keyDown(input, { key: "F3", shiftKey: true });
  flush();
  expect(status()).toBe("1 of 3");
  fireEvent.click(button("Match case"));
  flush();
  expect(button("Match case").getAttribute("aria-pressed")).toBe("true");
  expect(status()).toBe("1 of 2");
  fireEvent.click(button("Match whole word"));
  flush();
  expect(status()).toBe("No matches");
  expect(view.state.selection.main.empty).toBe(true);
  fireEvent.input(input, { target: { value: "Find" } });
  flush();
  expect(status()).toBe("1 of 1");
  const search = editorSearchTarget(() => view);
  search.focus();
  expect(document.activeElement).toBe(view.contentDOM);
  search.open();
  expect(document.activeElement).toBe(input);
  expect(ui.container.querySelectorAll("search")).toHaveLength(1);
  expect(getSearchQuery(view.state).wholeWord).toBe(true);
  fireEvent.click(button("Clear search"));
  flush();
  expect(status()).toBe("");
  expect(getSearchQuery(view.state).search).toBe("");
  expect(view.state.selection.main.empty).toBe(true);
  expect(document.activeElement).toBe(input);
  fireEvent.keyDown(input, { key: "Escape" });
  flush();
  expect(searchPanelOpen(view.state)).toBe(false);
  expect(ui.container.querySelector("search")).toBeNull();
  expect(document.activeElement).toBe(view.contentDOM);
});

test("keeps the active field visible when a split shrinks and stops observing on close", async () => {
  const { open, ui, button, view } = findSetup("one two");
  let resize!: (entries: { target: Element }[]) => void;
  const disconnect = vi.fn();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: typeof resize) {
        resize = callback;
      }
      observe = vi.fn();
      disconnect = disconnect;
    },
  );
  const input = open();
  const bar = input.closest("search");
  fireEvent.input(input, { target: { value: "two" } });
  flush();
  fireEvent.click(button("Toggle replace"));
  flush();
  await Promise.resolve();
  const replace = ui.getByRole("textbox", { name: "Replace" });
  const reveal = vi.fn();
  Object.assign(replace, { scrollIntoView: reveal });
  const dispatch = vi.spyOn(view, "dispatch");
  resize([{ target: view.scrollDOM }]);
  expect(dispatch).toHaveBeenCalledWith({ scrollIntoView: true });
  expect(reveal).not.toHaveBeenCalled();
  Object.defineProperty(bar, "scrollHeight", { value: 160 });
  resize([]);
  expect(reveal).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
  const refocus = vi.fn();
  Object.assign(input, { scrollIntoView: refocus });
  input.focus({ preventScroll: true });
  expect(refocus).toHaveBeenCalledOnce();
  view.focus();
  dispatch.mockClear();
  resize([{ target: view.scrollDOM }]);
  expect(dispatch).not.toHaveBeenCalled();
  expect(refocus).toHaveBeenCalledOnce();
  fireEvent.click(button("Close search"));
  flush();
  expect(disconnect).toHaveBeenCalledOnce();
});

test("validates regexes and replaces the current result or all captures through undoable changes", async () => {
  const { view, ui, button, status, open, onChange } =
    findSetup("tip1 tip2 tip3");
  const input = open();
  fireEvent.click(button("Use regular expression"));
  fireEvent.input(input, { target: { value: "(" } });
  flush();
  expect(status()).toBe("Invalid regex");
  expect(input.getAttribute("aria-invalid")).toBe("true");
  expect(button("Next match").disabled).toBe(true);
  fireEvent.keyDown(input, { key: "Enter" });
  expect(ui.container.querySelectorAll("search")).toHaveLength(1);
  expect(ui.queryByRole("textbox", { name: "Replace" })).toBeNull();
  fireEvent.click(button("Toggle replace"));
  const replacement = await ui.findByRole<HTMLInputElement>("textbox", {
    name: "Replace",
  });
  expect(document.activeElement).toBe(replacement);
  expect(replacement.autocomplete).toBe("off");
  expect(replacement.getAttribute("spellcheck")).toBe("false");
  expect(button("Replace all").disabled).toBe(true);
  fireEvent.input(input, { target: { value: "tip([0-9])" } });
  fireEvent.input(replacement, { target: { value: "item-$1" } });
  flush();
  expect(status()).toBe("1 of 3");
  fireEvent.compositionStart(replacement);
  fireEvent.keyDown(replacement, { key: "Enter" });
  fireEvent.compositionEnd(replacement);
  fireEvent.keyDown(replacement, { key: "Enter", isComposing: true });
  expect(onChange).not.toHaveBeenCalled();
  fireEvent.keyDown(replacement, { key: "Enter" });
  flush();
  expect(view.state.doc.toString()).toBe("item-1 tip2 tip3");
  expect(status()).toBe("1 of 2");
  const replace = button("Replace all");
  replace.focus();
  fireEvent.click(replace);
  flush();
  expect(replace.disabled).toBe(true);
  fireEvent.focusOut(replace);
  expect(document.activeElement).toBe(replacement);
  expect(view.state.doc.toString()).toBe("item-1 item-2 item-3");
  expect(status()).toBe("No matches");
  expect(onChange).toHaveBeenCalledTimes(2);
  expect(undo(view)).toBe(true);
  flush();
  expect(view.state.doc.toString()).toBe("item-1 tip2 tip3");
  expect(status()).toBe("1 of 2");
});

test("selects all matches and stops counting once the panel closes", () => {
  const { view, open, button, status } = findSetup("one one one");
  const input = open();
  const scans = vi.spyOn(SearchQuery.prototype, "getCursor");
  fireEvent.compositionStart(input);
  fireEvent.input(input, { target: { value: "on" } });
  expect(scans).not.toHaveBeenCalled();
  input.value = "one";
  fireEvent.compositionEnd(input);
  fireEvent.input(input);
  flush();
  expect(scans).toHaveBeenCalledOnce();
  expect(status()).toBe("1 of 3");
  fireEvent.click(button("Select all matches"));
  expect(view.state.selection.ranges.map(({ from }) => from)).toEqual([
    0, 4, 8,
  ]);
  expect(document.activeElement).toBe(view.contentDOM);
  flush();
  expect(searchPanelOpen(view.state)).toBe(false);
  view.dispatch({ changes: { from: 0, insert: "one " } });
  view.dispatch({ selection: { anchor: 0 } });
  expect(scans).toHaveBeenCalledOnce();
});

test("keeps live highlighting but waits for navigation before searching a large file", () => {
  const doc = `${"line\n".repeat(14000)}last`;
  const { open, status, view } = findSetup(doc);
  const input = open();
  fireEvent.input(input, { target: { value: "last" } });
  flush();
  expect(status()).toBe("Enter to find");
  expect(view.state.selection.main.from).toBe(0);
  fireEvent.keyDown(input, { key: "Enter" });
  expect(view.state.selection.main.from).toBe(doc.indexOf("last"));
  flush();
  expect(status()).toBe("Match on line 14001");
  view.dispatch({ selection: { anchor: 0 } });
  flush();
  expect(status()).toBe("Enter to find");
  fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
  flush();
  expect(status()).toBe("Match on line 14001");
  fireEvent.input(input, { target: { value: "missing" } });
  fireEvent.keyDown(input, { key: "Enter" });
  flush();
  expect(status()).toBe("No matches");
  expect(view.state.selection.main.empty).toBe(true);
  expect(document.activeElement).toBe(input);
});

test.each([
  { prefix: "", count: 501 },
  { prefix: "line\n".repeat(14000), count: 1000 },
])(
  "selects $count non-overlapping ranges despite a truncated navigation count",
  ({ prefix, count }) => {
    const { open, status, view, button } = findSetup(
      prefix + "aa".repeat(count),
    );
    const input = open();
    fireEvent.input(input, { target: { value: "aa" } });
    flush();
    if (!prefix) expect(status()).toBe("1 of 1000+");
    const all = button("Select all matches");
    expect(all.disabled).toBe(false);
    fireEvent.click(all);
    flush();
    expect(view.state.selection.ranges).toHaveLength(count);
    expect(view.state.selection.ranges.at(-1)).toMatchObject({
      from: prefix.length + count * 2 - 2,
      to: prefix.length + count * 2,
    });
    expect(searchPanelOpen(view.state)).toBe(false);
  },
);

test("retries selection after a document edit brings it within the limit", () => {
  const { open, view, button, status, setReadOnly } = findSetup(
    "x ".repeat(1001),
  );
  const input = open();
  fireEvent.input(input, { target: { value: "x" } });
  flush();
  const all = button("Select all matches");
  all.focus();
  fireEvent.click(all);
  flush();
  expect(all.disabled).toBe(true);
  fireEvent.focusOut(all);
  expect(document.activeElement).toBe(input);
  expect(status()).toBe("1 of 1000+ · Select all is limited to 1000 matches");
  expect(button("Next match").disabled).toBe(false);
  fireEvent.keyDown(input, { key: "Enter" });
  flush();
  expect(status()).toBe("2 of 1000+ · Select all is limited to 1000 matches");
  setReadOnly(true);
  flush();
  expect(status()).toBe("2 of 1000+");
  setReadOnly(false);
  flush();
  view.dispatch({ changes: { from: 2000, to: 2002 } });
  flush();
  expect(status()).toBe("2 of 1000");
  expect(button("Select all matches").disabled).toBe(false);
  fireEvent.click(button("Select all matches"));
  flush();
  expect(view.state.selection.ranges).toHaveLength(1000);
  expect(searchPanelOpen(view.state)).toBe(false);
});

test("reports large selections that are empty or above the limit without closing the bar", () => {
  const { open, status, view, button } = findSetup(
    `${"line\n".repeat(14000)}end end`,
  );
  const input = open();
  const select = () => button("Select all matches");
  function selectAll(value: string) {
    fireEvent.input(input, { target: { value } });
    flush();
    expect(select().disabled).toBe(false);
    const all = select();
    all.focus();
    fireEvent.click(all);
    flush();
    if (all.disabled) fireEvent.focusOut(all);
  }
  selectAll("missing");
  expect(status()).toBe("No matches");
  expect(document.activeElement).toBe(input);
  expect(select().disabled).toBe(true);
  selectAll("line");
  expect(status()).toBe(
    "1000+ matches · Select all is limited to 1000 matches",
  );
  expect(select().disabled).toBe(true);
  expect(button("Next match").disabled).toBe(false);
  expect(document.activeElement).toBe(input);
  expect(view.state.selection.main.empty).toBe(true);
  selectAll("end");
  expect(view.state.selection.ranges.map(({ from }) => from)).toEqual([
    70000, 70004,
  ]);
  expect(searchPanelOpen(view.state)).toBe(false);
});

test("adapts an open search to read-only changes and restores focus on close", () => {
  const { view, ui, open, button, status, setReadOnly } = findSetup(
    "x x",
    true,
  );
  const input = open();
  expect(input.closest("search")?.getAttribute("aria-label")).toBe(
    "Find in file",
  );
  expect(ui.queryByRole("button", { name: "Toggle replace" })).toBeNull();
  fireEvent.input(input, { target: { value: "x" } });
  flush();
  expect(status()).toBe("1 of 2");
  fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
  flush();
  expect(status()).toBe("2 of 2");
  setReadOnly(false);
  flush();
  fireEvent.click(button("Toggle replace"));
  flush();
  expect(button("Replace all").disabled).toBe(false);
  setReadOnly(true);
  flush();
  expect(ui.queryByRole("button", { name: "Replace all" })).toBeNull();
  expect(view.state.doc.toString()).toBe("x x");
  fireEvent.click(button("Close search"));
  flush();
  expect(document.activeElement).toBe(view.contentDOM);
});
