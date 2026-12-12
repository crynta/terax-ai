import {
  type EditorState,
  Prec,
  StateEffect,
  StateField,
} from "@codemirror/state";
import {
  Decoration,
  type DecorationSet,
  EditorView,
  keymap,
  ViewPlugin,
  WidgetType,
} from "@codemirror/view";
import { historyOpen } from "./historyPopover";

const setSuggestion = StateEffect.define<string>();

function canSuggest(state: EditorState): boolean {
  const { main, ranges } = state.selection;
  return (
    !state.readOnly &&
    state.doc.length > 0 &&
    ranges.length === 1 &&
    main.empty &&
    main.head === state.doc.length &&
    !historyOpen(state)
  );
}

const suggestionField = StateField.define<string>({
  create: () => "",
  update(value, tr) {
    if (!canSuggest(tr.state)) return "";
    for (const e of tr.effects) if (e.is(setSuggestion)) return e.value;
    if (tr.docChanged) {
      if (!value) return value;
      const doc = tr.state.doc.toString();
      return value.startsWith(doc) && value.length > doc.length ? value : "";
    }
    return value;
  },
});

class GhostWidget extends WidgetType {
  constructor(private readonly text: string) {
    super();
  }
  eq(other: GhostWidget) {
    return other.text === this.text;
  }
  toDOM() {
    const span = document.createElement("span");
    span.className = "cm-ghost";
    span.textContent = this.text;
    return span;
  }
  ignoreEvent() {
    return false;
  }
}

function tail(state: EditorState): string | null {
  const sugg = state.field(suggestionField, false);
  if (!sugg) return null;
  const doc = state.doc.toString();
  if (!sugg.startsWith(doc) || sugg.length <= doc.length) return null;
  return sugg.slice(doc.length);
}

const ghostDecorations = EditorView.decorations.compute(
  [suggestionField, "doc", "selection"],
  (state): DecorationSet => {
    const t = tail(state);
    if (t === null) return Decoration.none;
    return Decoration.set([
      Decoration.widget({
        widget: new GhostWidget(t),
        side: 1,
      }).range(state.doc.length),
    ]);
  },
);

function acceptInlineSuggestion(view: EditorView): boolean {
  const t = tail(view.state);
  if (t === null) return false;
  view.dispatch(view.state.replaceSelection(t), {
    effects: setSuggestion.of(""),
  });
  return true;
}

function fetcherPlugin(fetch: (line: string) => Promise<string | null>) {
  return ViewPlugin.define((view) => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let revision = 0;
    const cancel = () => {
      clearTimeout(timer);
      revision++;
    };
    return {
      update({ state, startState, docChanged }) {
        const eligible = canSuggest(state);
        if (!docChanged && eligible === canSuggest(startState)) return;
        cancel();
        if (!eligible) return;

        // Editing back to the same prefix must not revive an earlier reply.
        const request = revision;
        const publish = (suggestion: string | null) => {
          if (request !== revision) return;
          const next = suggestion ?? "";
          if (view.state.field(suggestionField) !== next)
            view.dispatch({ effects: setSuggestion.of(next) });
        };
        timer = setTimeout(() => {
          void fetch(state.doc.toString()).then(publish, () => publish(null));
        }, 70);
      },
      destroy: cancel,
    };
  });
}

export function inlineSuggestion(
  fetch: (line: string) => Promise<string | null>,
) {
  return [
    suggestionField,
    ghostDecorations,
    fetcherPlugin(fetch),
    Prec.highest(
      keymap.of([
        { key: "ArrowRight", run: acceptInlineSuggestion },
        { key: "End", run: acceptInlineSuggestion },
        { key: "Mod-f", run: acceptInlineSuggestion },
      ]),
    ),
  ];
}
