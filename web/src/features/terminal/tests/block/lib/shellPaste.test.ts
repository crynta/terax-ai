import { EditorSelection, EditorState } from "@codemirror/state";
import { expect, it, vi } from "vitest";
import { createShellEditor } from "../../../block/lib/shellEditorCore";
import { shellPasteChange } from "../../../block/lib/shellPaste";

it.each([
  ["one\r\ntwo", "one two", [3, 7]],
  ["中\n🚀", "中 🚀", [1, 4]],
  ["\nB", " B", [0, 2]],
  ["A\n", "A ", [1, 2]],
  ["one", "one one", [3, 7]],
  ["a\nb\nc", "a\nb\nc a\nb\nc", [5, 11]],
] as const)(
  "pastes %j into two selections in document order",
  (input, expected, heads) => {
    const state = EditorState.create({
      doc: "a b",
      selection: EditorSelection.create(
        [EditorSelection.range(1, 0), EditorSelection.range(2, 3)],
        1,
      ),
      extensions: EditorState.allowMultipleSelections.of(true),
    });
    const next = state.update(shellPasteChange(state, input)).state;
    expect(next.doc.toString()).toBe(expected);
    expect(next.selection.mainIndex).toBe(1);
    expect(next.selection.ranges.map((range) => range.head)).toEqual(heads);
    expect(next.selection.ranges.every((range) => range.empty)).toBe(true);
  },
);

it("keeps all lines for a single selection", () => {
  const state = EditorState.create({
    doc: "echo x",
    selection: { anchor: 5, head: 6 },
  });
  const next = state.update(shellPasteChange(state, "one\r\ntwo")).state;
  expect(next.doc.toString()).toBe("echo one\ntwo");
  expect(next.selection.main.head).toBe(next.doc.length);
});

it.each([
  ["abc", [1], "pick", "pick\nabc", [6], [-1]],
  ["abc", [0, 2], "pick", "pick\nabc", [5, 7], [-1, 0]],
  ["abc\ndef", [1, 5], "X\r\nY", "X\nabc\nY\ndef", [3, 9], [-1, -1]],
  ["a\nb", [0, 2], "ok", "ok\na\nok\nb", [3, 8], [-1, -1]],
] as const)(
  "pastes copied lines once per destination line in %j at %j",
  (doc, cursors, text, result, heads, associations) => {
    const state = EditorState.create({
      doc,
      selection: EditorSelection.create(
        cursors.map((head) => EditorSelection.cursor(head)),
        cursors.length - 1,
      ),
      extensions: EditorState.allowMultipleSelections.of(true),
    });
    const copied = text.replaceAll("\r\n", "\n");
    const next = state.update(shellPasteChange(state, text, copied)).state;
    expect(next.doc.toString()).toBe(result);
    expect(next.selection.ranges.map((range) => range.head)).toEqual(heads);
    expect(next.selection.ranges.map((range) => range.assoc)).toEqual(
      associations,
    );
    expect(next.selection.mainIndex).toBe(cursors.length - 1);
  },
);

it("inserts different clipboard text inline and replaces a selection even for a line copy", () => {
  const state = EditorState.create({ doc: "abc", selection: { anchor: 1 } });
  expect(
    state.update(shellPasteChange(state, "X", "Y")).newDoc.toString(),
  ).toBe("aXbc");
  const selected = state.update({ selection: { anchor: 1, head: 2 } }).state;
  expect(
    selected.update(shellPasteChange(selected, "X", "X")).newDoc.toString(),
  ).toBe("aXc");
});

function mountEditor(onPasteTargetChange = vi.fn()) {
  return createShellEditor({
    parent: document.body,
    fontFamily: "monospace",
    fontSize: 14,
    fontWeight: "400",
    environment: { windows: () => false, paths: async () => null },
    onSubmit: vi.fn(),
    onInterrupt: vi.fn(),
    onPasteTargetChange,
  });
}

it("remembers a whole-line copy until the editor copies a selection", () => {
  const editor = mountEditor();
  try {
    editor.setValue("git\nstatus");
    editor.focus();
    const { view } = editor;
    const copy = () => {
      const setData = vi.fn();
      const event = Object.assign(
        new Event("copy", { bubbles: true, cancelable: true }),
        {
          clipboardData: { setData, clearData: vi.fn() },
        },
      );
      view.contentDOM.dispatchEvent(event);
      expect(setData).toHaveBeenCalledWith("text/plain", "status");
    };
    copy();
    expect(editor.copiedLines).toBe("status");
    view.dispatch({ selection: EditorSelection.single(4, 10) });
    copy();
    expect(editor.copiedLines).toBeNull();
  } finally {
    editor.destroy();
  }
});

it("pastes inline after the shortcut copies the same text as a line copy", () => {
  const editor = mountEditor();
  try {
    editor.setValue("git \nstatus");
    editor.focus();
    const { view } = editor;
    view.contentDOM.dispatchEvent(
      Object.assign(new Event("copy", { cancelable: true }), {
        clipboardData: { setData: vi.fn(), clearData: vi.fn() },
      }),
    );
    expect(editor.copiedLines).toBe("status");
    view.dispatch({ selection: EditorSelection.single(5, 11) });
    const text = editor.copySelection() ?? "";
    expect(text).toBe("status");
    expect(editor.copiedLines).toBeNull();
    view.dispatch({ selection: EditorSelection.single(4) });
    const change = shellPasteChange(view.state, text, editor.copiedLines);
    expect(view.state.update(change).newDoc.toString()).toBe(
      "git status\nstatus",
    );
    view.contentDOM.dispatchEvent(
      Object.assign(new Event("paste", { cancelable: true }), {
        clipboardData: { getData: () => text },
      }),
    );
    expect(editor.getValue()).toBe("git status\nstatus");
    expect(editor.copySelection()).toBeNull();
    view.dispatch({
      selection: EditorSelection.create([
        EditorSelection.range(0, 3),
        EditorSelection.cursor(4),
        EditorSelection.range(11, 17),
      ]),
    });
    expect(editor.copySelection()).toBe("git\nstatus");
  } finally {
    editor.destroy();
  }
});

it("invalidates delayed pastes on edits and selection moves but keeps a paste sequence", () => {
  const changed = vi.fn();
  const editor = mountEditor(changed);
  try {
    const { view } = editor;
    for (const text of ["git ", "status"]) {
      view.dispatch(shellPasteChange(view.state, text), {
        userEvent: "input.paste",
      });
    }
    view.dispatch({ selection: view.state.selection, scrollIntoView: true });
    expect(editor.getValue()).toBe("git status");
    expect(changed).not.toHaveBeenCalled();
    view.dispatch({ selection: EditorSelection.single(0, 3) });
    expect(changed).toHaveBeenCalledTimes(1);
    view.dispatch({ selection: EditorSelection.single(10) });
    expect(changed).toHaveBeenCalledTimes(2);
    // Same length, same caret, different draft.
    view.dispatch({ changes: { from: 0, to: 10, insert: "echo hello" } });
    expect(changed).toHaveBeenCalledTimes(3);
  } finally {
    editor.destroy();
  }
});
