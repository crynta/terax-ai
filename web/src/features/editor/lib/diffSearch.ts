import { editorSearchTarget } from "@/features/editor/EditorSearchPanel";
import type { DiffSearch } from "@/features/panes";
import { uncollapseUnchanged } from "@codemirror/merge";
import { EditorState, type StateEffect } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

export type DiffSearchProps = {
  registerCapabilities?: (capabilities: DiffSearch) => () => void;
};

export function bindDiffSearch(props: DiffSearchProps) {
  let release: (() => void) | undefined;
  return (view: EditorView | null) => {
    release?.();
    release = view
      ? props.registerCapabilities?.({ search: editorSearchTarget(() => view) })
      : undefined;
  };
}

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
