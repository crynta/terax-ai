import { EditorSelection, type EditorState } from "@codemirror/state";

/** Match CodeMirror's line distribution when a paste bypasses its DOM handler. */
export function shellPasteChange(state: EditorState, text: string) {
  const count = state.selection.ranges.length;
  if (count === 1) return state.replaceSelection(text);
  const value = state.toText(text);
  if (value.lines !== count) return state.replaceSelection(value);

  let line = 1;
  return state.changeByRange(({ from, to }) => {
    const insert = value.line(line++).text;
    return {
      changes: { from, to, insert },
      range: EditorSelection.cursor(from + insert.length, -1),
    };
  });
}
