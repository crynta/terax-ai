import { uncollapseUnchanged } from "@codemirror/merge";
import { EditorState, type StateEffect } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

// Merge views cover unchanged lines with block replacements. Reveal only the
// one containing the search selection, before CodeMirror scrolls to it.
export const revealDiffMatch = EditorState.transactionExtender.of((tr) => {
  if (!tr.selection || !tr.isUserEvent("select.search")) return null;
  const { from, to } = tr.selection.main;
  const effects: StateEffect<number>[] = [];
  for (const decorations of tr.startState.facet(EditorView.decorations)) {
    if (typeof decorations === "function") continue;
    decorations.between(from, to, (start, end, decoration) => {
      if (decoration.spec.block && start < end)
        effects.push(uncollapseUnchanged.of(start));
    });
  }
  return { effects };
});
