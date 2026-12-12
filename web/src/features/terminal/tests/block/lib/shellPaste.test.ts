import { EditorSelection, EditorState } from "@codemirror/state";
import { expect, it } from "vitest";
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
