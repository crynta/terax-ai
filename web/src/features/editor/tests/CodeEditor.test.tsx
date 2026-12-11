import { EditorView } from "@codemirror/view";
import { getCM, Vim } from "@replit/codemirror-vim";
import { cleanup, render } from "@solidjs/testing-library";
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
