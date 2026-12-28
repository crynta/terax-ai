import { redo, undo } from "@codemirror/commands";
import { EditorView } from "@codemirror/view";
import { getCM, Vim } from "@replit/codemirror-vim";
import { cleanup, render } from "@solidjs/testing-library";
import { createEffect, createSignal, flush } from "solid-js";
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

test("keeps live edits and the selection when a tab gets a new dirty flag", () => {
  const [tab, setTab] = createSignal({ path: "/tmp/notes.txt", dirty: false });
  const changed = vi.fn();
  const attached = vi.fn<(view: EditorView | null) => void>();
  render(() => (
    <CodeEditor
      path={tab().path}
      content="disk"
      size={4}
      onChange={changed}
      onViewChange={attached}
    />
  ));
  flush();
  const view = attached.mock.calls[0]?.[0];
  if (!view) throw new Error("Editor was not mounted");
  view.dispatch({
    changes: { from: 4, insert: " 𠮷" },
    selection: { anchor: 4, head: 7 },
  });
  setTab((previous) => ({ ...previous, dirty: true }));
  flush();
  expect(attached).toHaveBeenCalledOnce();
  expect(view.state.doc.toString()).toBe("disk 𠮷");
  expect(view.state.selection.main).toMatchObject({ anchor: 4, head: 7 });
  view.dispatch({ selection: { anchor: 7, head: 4 } });
  setTab((previous) => ({ ...previous, dirty: false }));
  flush();
  expect(attached).toHaveBeenCalledOnce();
  expect(view.state.selection.main).toMatchObject({ anchor: 7, head: 4 });
  expect(changed).toHaveBeenCalledExactlyOnceWith("disk 𠮷");
  expect(undo(view)).toBe(true);
  expect(view.state.doc.toString()).toBe("disk");
  expect(redo(view)).toBe(true);
  expect(view.state.doc.toString()).toBe("disk 𠮷");
});

test("applies a retained draft that arrives during view creation after rename", () => {
  const [path, setPath] = createSignal("/tmp/old.txt");
  const [snapshot, setSnapshot] = createSignal("disk");
  const changed = vi.fn();
  let current: EditorView | null = null;
  render(() => {
    // FilePane publishes the retained draft when its path effect runs.
    createEffect(path, (source) => {
      if (source === "/tmp/new.txt") setSnapshot("my draft");
    });
    return (
      <CodeEditor
        path={path()}
        content={snapshot()}
        size={4}
        onChange={changed}
        onViewChange={(view) => {
          current = view;
        }}
      />
    );
  });
  flush();
  const initial = current as EditorView | null;
  if (!initial) throw new Error("Editor was not mounted");
  initial.dispatch({ changes: { from: 0, to: 4, insert: "my draft" } });
  setPath("/tmp/new.txt");
  flush();
  const renamed = current as EditorView | null;
  expect(renamed?.state.doc.toString()).toBe("my draft");
  if (renamed) undo(renamed);
  expect(renamed?.state.doc.toString()).toBe("my draft");
  setSnapshot("reloaded");
  flush();
  expect(renamed?.state.doc.toString()).toBe("reloaded");
  expect(changed).toHaveBeenCalledExactlyOnceWith("my draft");
});

test("a formatted snapshot keeps the cursor and every undo step", () => {
  const start = "a = 1\nlet  b=2\nc = 3\nlet  d=4\nend";
  const [content, setContent] = createSignal(start);
  const changed = vi.fn((text: string) => setContent(text));
  let current: EditorView | null = null;
  render(() => (
    <CodeEditor
      path="/tmp/format.js"
      content={content()}
      size={start.length}
      onChange={changed}
      onViewChange={(view) => {
        current = view;
      }}
    />
  ));
  flush();
  const view = current as EditorView | null;
  if (!view) throw new Error("Editor was not mounted");
  const typed = start.replace("c = 3", "c = 30");
  view.dispatch({
    changes: { from: start.indexOf("\nlet  d"), insert: "0" },
    selection: { anchor: typed.indexOf("\nlet  d") },
  });
  flush();

  const formatted = typed
    .replace("let  b=2", "let b = 2;")
    .replace("let  d=4", "let d = 4;");
  setContent(formatted);
  flush();
  expect(view.state.doc.toString()).toBe(formatted);
  expect(view.state.selection.main.head).toBe(formatted.indexOf("\nlet d"));
  expect(changed).toHaveBeenCalledOnce();

  expect(undo(view)).toBe(true);
  expect(view.state.doc.toString()).toBe(typed);
  expect(undo(view)).toBe(true);
  expect(view.state.doc.toString()).toBe(start);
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
  onLanguageChange.mockClear();
  setSize(9);
  flush();
  expect(onLanguageChange).not.toHaveBeenCalled();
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

test("names the editor textbox and honors a pane override", () => {
  let current: EditorView | null = null;
  const mounted = render(() => (
    <CodeEditor
      path="/tmp/notes.txt"
      content="one"
      size={3}
      onViewChange={(view) => {
        current = view;
      }}
    />
  ));
  flush();
  const first = current as EditorView | null;
  if (!first) throw new Error("Editor was not mounted");
  expect(first.contentDOM.getAttribute("aria-label")).toBe("File editor");
  mounted.unmount();

  render(() => (
    <CodeEditor
      path="/tmp/notes.txt"
      content="one"
      size={3}
      ariaLabel="File diff"
      onViewChange={(view) => {
        current = view;
      }}
    />
  ));
  flush();
  const second = current as EditorView | null;
  if (!second) throw new Error("Editor was not mounted");
  expect(second.contentDOM.getAttribute("aria-label")).toBe("File diff");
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
