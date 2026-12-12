import type { SearchMatches } from "@/core/searchTarget";
import {
  findNext,
  findPrevious,
  getSearchQuery,
  SearchQuery,
  setSearchQuery,
} from "@codemirror/search";
import type { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { createSignal } from "solid-js";

// A miss scans the entire document synchronously. Bound the extra work on
// each keystroke independently of the number of matches, including on edits.
const MAX_INDEX_LENGTH = 64 * 1024;
const MAX_MATCHES = 1000;

function indexMatches(state: EditorState, query: SearchQuery) {
  const doc = state.doc;
  if (doc.length > MAX_INDEX_LENGTH) return { doc, query };
  const cursor = query.getCursor(state);
  const ranges: { from: number; to: number }[] = [];
  let match = cursor.next();
  while (!match.done && ranges.length < MAX_MATCHES) {
    ranges.push(match.value);
    match = cursor.next();
  }
  return { doc, query, ranges, truncated: !match.done };
}

export function createEditorSearch(getView: () => EditorView | null) {
  const [matches, setMatches] = createSignal<SearchMatches>();
  let index: ReturnType<typeof indexMatches> | undefined;

  function reset() {
    index = undefined;
    setMatches(undefined);
  }

  function report(state: EditorState) {
    const query = getSearchQuery(state);
    if (!query.valid) return reset();
    if (index?.doc !== state.doc || index.query !== query)
      index = indexMatches(state, query);
    if (!index.ranges) return setMatches(undefined);
    const { from, to } = state.selection.main;
    const current =
      index.ranges.findIndex((r) => r.from === from && r.to === to) + 1;
    const total = index.ranges.length;
    const truncated = index.truncated;
    setMatches((previous) =>
      previous?.query === query.search &&
      previous.current === current &&
      previous.total === total &&
      previous.truncated === truncated
        ? previous
        : { query: query.search, current, total, truncated },
    );
  }

  function find(query: string, move = findNext) {
    const view = getView();
    if (!view) return reset();
    const previous = getSearchQuery(view.state);
    if (!query && previous !== index?.query) return reset();
    if (previous.search !== query || previous !== index?.query) {
      reset();
      view.dispatch({
        effects: setSearchQuery.of(new SearchQuery({ search: query })),
      });
    }
    if (!query) return reset();
    move(view);
    if (!index) report(view.state);
  }

  return {
    target: {
      kind: "editor" as const,
      matches,
      setQuery: (query: string) => find(query),
      clearQuery: () => find(""),
      findNext: (query: string) => find(query),
      findPrevious: (query: string) => find(query, findPrevious),
      focus: () => getView()?.focus(),
    },
    reset,
    // Only the header starts counting. CodeMirror's own find panel stays independent.
    extension: EditorView.updateListener.of(
      ({ state, docChanged, selectionSet }) => {
        if (!index) return;
        if (getSearchQuery(state) !== index.query) reset();
        else if (docChanged || selectionSet) report(state);
      },
    ),
  };
}
