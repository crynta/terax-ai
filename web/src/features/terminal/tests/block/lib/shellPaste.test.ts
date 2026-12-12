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

it("invalidates delayed pastes on edits and selection moves but keeps a paste sequence", () => {
  const changed = vi.fn();
  const editor = createShellEditor({
    parent: document.body,
    fontFamily: "monospace",
    fontSize: 14,
    fontWeight: "400",
    environment: { windows: () => false, paths: async () => null },
    onSubmit: vi.fn(),
    onInterrupt: vi.fn(),
    onPasteTargetChange: changed,
  });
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
