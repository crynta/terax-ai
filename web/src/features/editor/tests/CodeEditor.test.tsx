import { editorSearchTarget } from "@/features/editor/EditorSearchPanel";
import { undo } from "@codemirror/commands";
import {
  getSearchQuery,
  SearchQuery,
  searchPanelOpen,
} from "@codemirror/search";
import { EditorView } from "@codemirror/view";
import { getCM, Vim } from "@replit/codemirror-vim";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { CodeEditor, SYNTAX_MAX_BYTES } from "../CodeEditor";
import { defaultEditorPreferences } from "../editorPreferences";

vi.mock("@/core/fonts", () => ({ detectMonoFontFamily: () => "monospace" }));

beforeEach(() => {
  // jsdom omits the Range geometry used by CodeMirror's cursor layer.
  const createRange = document.createRange.bind(document);
  vi.spyOn(document, "createRange").mockImplementation(() =>
    Object.assign(createRange(), {
      getClientRects: () => [],
      getBoundingClientRect: () => new DOMRect(),
    }),
  );
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function findSetup(content: string, initiallyReadOnly = false) {
  const [readOnly, setReadOnly] = createSignal(initiallyReadOnly);
  const onChange = vi.fn();
  const ui = render(() => (
    <CodeEditor
      path="/tmp/notes.txt"
      content={content}
      size={content.length}
      readOnly={readOnly()}
      syntax={false}
      onChange={onChange}
    />
  ));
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
  return { view, ui, button, status, open, onChange, setReadOnly };
}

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
  view.focus();
  editorSearchTarget(() => view).open();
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
  fireEvent.click(button("Replace all"));
  flush();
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
  fireEvent.input(input, { target: { value: "missing" } });
  fireEvent.keyDown(input, { key: "Enter" });
  flush();
  expect(status()).toBe("No matches");
  expect(view.state.selection.main.empty).toBe(true);
  expect(document.activeElement).toBe(input);
});

test("adapts an open search to read-only changes and restores focus on close", () => {
  const { view, ui, open, button, status, setReadOnly } = findSetup(
    "x x",
    true,
  );
  const input = open();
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

test("toggles Vim on a live buffer and binds :w to this view", () => {
  const [enabled, setEnabled] = createSignal(false);
  const onSave = vi.fn();
  let current: EditorView | null = null;
  const { container, unmount } = render(() => (
    <CodeEditor
      path="/tmp/message.txt"
      content="one"
      size={3}
      preferences={{ ...defaultEditorPreferences, vimMode: enabled() }}
      onSave={onSave}
      onViewChange={(view) => {
        current = view;
      }}
    />
  ));
  flush();
  const view = current as EditorView | null;
  if (!view) throw new Error("Editor was not mounted");

  expect(getCM(view)).toBeNull();
  view.dispatch({ changes: { from: 3, insert: " two" } });
  setEnabled(true);
  flush();

  const adapter = getCM(view);
  if (!adapter?.state.vim) throw new Error("Vim mode was not enabled");
  Vim.handleEx(adapter as Parameters<typeof Vim.handleEx>[0], "w");
  expect(onSave).toHaveBeenCalledOnce();
  expect(current).toBe(view);
  expect(view.state.doc.toString()).toBe("one two");

  setEnabled(false);
  flush();
  expect(getCM(view)).toBeNull();
  expect(view.state.doc.toString()).toBe("one two");

  unmount();
  expect(current).toBeNull();
  expect(container.querySelector(".cm-editor")).toBeNull();
});

test("forwards local edits once and accepts external read-only snapshots", () => {
  const [content, setContent] = createSignal("first");
  const [readOnly, setReadOnly] = createSignal(false);
  const onChange = vi.fn((text: string) => setContent(text));
  let current: EditorView | null = null;
  render(() => (
    <CodeEditor
      path="/tmp/message.txt"
      content={content()}
      size={5}
      readOnly={readOnly()}
      preferences={{ ...defaultEditorPreferences, wrapColumn: 80 }}
      onChange={onChange}
      onViewChange={(view) => {
        current = view;
      }}
    />
  ));
  flush();
  const view = current as EditorView | null;
  if (!view) throw new Error("Editor was not mounted");

  expect(view.dom.querySelector(".cm-activeLine")).not.toBeNull();
  expect(view.contentDOM.classList.contains("cm-lineWrapping")).toBe(true);

  view.dispatch({ changes: { from: 5, insert: " line" } });
  flush();
  expect(onChange).toHaveBeenCalledExactlyOnceWith("first line");

  setContent("disk\r\nreload");
  setReadOnly(true);
  flush();
  expect(current).toBe(view);
  expect(view.state.doc.toString()).toBe("disk\nreload");
  expect(view.state.readOnly).toBe(true);
  expect(view.state.facet(EditorView.editable)).toBe(false);
  expect(view.dom.querySelector(".cm-activeLine")).toBeNull();
  expect(view.contentDOM.classList.contains("cm-lineWrapping")).toBe(false);
  expect(onChange).toHaveBeenCalledTimes(1);
});

test("applies a lazy grammar and disables syntax for large files", async () => {
  const [size, setSize] = createSignal(8);
  const onLanguageChange = vi.fn();
  let current: EditorView | null = null;
  render(() => (
    <CodeEditor
      path="/tmp/notes.txt"
      overrideLanguage="ts"
      content="const x = 1"
      size={size()}
      onLanguageChange={onLanguageChange}
      onViewChange={(view) => {
        current = view;
      }}
    />
  ));
  flush();
  const view = current as EditorView | null;
  if (!view) throw new Error("Editor was not mounted");

  await vi.waitFor(() =>
    expect(onLanguageChange).toHaveBeenLastCalledWith("ts"),
  );
  expect(view.state.languageDataAt("commentTokens", 0)).toContainEqual({
    line: "//",
    block: { open: "/*", close: "*/" },
  });
  setSize(SYNTAX_MAX_BYTES + 1);
  flush();
  expect(onLanguageChange).toHaveBeenLastCalledWith(null);
  expect(view.state.languageDataAt("commentTokens", 0)).toEqual([]);
  setSize(SYNTAX_MAX_BYTES);
  flush();
  expect(current).toBe(view);
  expect(onLanguageChange).toHaveBeenLastCalledWith("ts");
  expect(view.state.languageDataAt("commentTokens", 0)).toContainEqual({
    line: "//",
    block: { open: "/*", close: "*/" },
  });
});

test("updates font size without rebuilding the editor", () => {
  const [fontSize, setFontSize] = createSignal(13);
  const onViewChange = vi.fn();
  const { container } = render(() => (
    <CodeEditor
      path="/tmp/message.txt"
      content="one"
      size={3}
      preferences={{ ...defaultEditorPreferences, fontSize: fontSize() }}
      onViewChange={onViewChange}
    />
  ));
  flush();
  const host = container.querySelector<HTMLElement>(".terax-code-editor");
  expect(host?.style.getPropertyValue("--editor-font-size")).toBe("13px");

  setFontSize(19);
  flush();
  expect(host?.style.getPropertyValue("--editor-font-size")).toBe("19px");
  expect(onViewChange).toHaveBeenCalledOnce();
});
