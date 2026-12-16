import {
  EditorSelection,
  type EditorState,
  type Transaction,
} from "@codemirror/state";

/** Repeated pastes share the caret left by the preceding paste. */
export function changesPasteTarget(tx: Transaction): boolean {
  return (
    (tx.docChanged ||
      (tx.selection !== undefined &&
        !tx.selection.eq(tx.startState.selection))) &&
    !tx.isUserEvent("input.paste")
  );
}

/** Match CodeMirror's line distribution when a paste bypasses its DOM handler. */
export function shellPasteChange(
  state: EditorState,
  text: string,
  copiedLines?: string | null,
) {
  const count = state.selection.ranges.length;
  if (count === 1 && !copiedLines) return state.replaceSelection(text);
  const value = state.toText(text);
  const wholeLines =
    copiedLines &&
    state.selection.ranges.every((range) => range.empty) &&
    value.toString() === copiedLines;
  const distribute = value.lines === count;
  if (!wholeLines && !distribute) return state.replaceSelection(value);

  let line = 1;
  let previous = -1;
  return state.changeByRange((range) => {
    const from = wholeLines ? state.doc.lineAt(range.from).from : range.from;
    if (wholeLines && from === previous) return { range };
    previous = from;
    const part = distribute ? value.line(line++).text : text;
    const insert = wholeLines ? state.toText(part + state.lineBreak) : part;
    return {
      changes: { from, to: wholeLines ? from : range.to, insert },
      range: EditorSelection.cursor(range.from + insert.length, -1),
    };
  });
}
