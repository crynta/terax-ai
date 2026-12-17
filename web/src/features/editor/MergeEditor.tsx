import "./mergeEditor.css";
import { editorSearch, editorSearchTarget } from "./EditorSearchPanel";
import { revealDiffMatch } from "./lib/diffSearch";
import type { DiffSearch } from "@/features/panes";
import { defaultKeymap } from "@codemirror/commands";
import {
  defaultHighlightStyle,
  foldGutter,
  foldKeymap,
  syntaxHighlighting,
} from "@codemirror/language";
import { unifiedMergeView } from "@codemirror/merge";
import { searchKeymap } from "@codemirror/search";
import { Compartment, EditorState, type Extension } from "@codemirror/state";
import {
  drawSelection,
  EditorView,
  highlightSpecialChars,
  keymap,
  lineNumbers,
} from "@codemirror/view";
import {
  buildSharedExtensions,
  DEFAULT_INDENT,
} from "@/core/editor/extensions";
import { createEffect, onSettled, untrack } from "solid-js";

export type DiffSearchProps = {
  registerCapabilities?: (capabilities: DiffSearch) => () => void;
};

type DiffContents = {
  originalContent: string;
  modifiedContent: string;
  language: Extension | null;
};

const themeSlot = new Compartment();
const dimensions = EditorView.theme({ "&": { height: "100%" } });

export function MergeEditor(
  props: DiffSearchProps & {
    contents: DiffContents;
    theme: Extension;
  },
) {
  let host!: HTMLDivElement;
  let current: EditorView | undefined;

  onSettled(() => {
    const { originalContent, modifiedContent, language } = untrack(
      () => props.contents,
    );
    const view = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: modifiedContent,
        extensions: [
          ...buildSharedExtensions(),
          editorSearch,
          revealDiffMatch,
          DEFAULT_INDENT,
          dimensions,
          themeSlot.of(untrack(() => props.theme)),
          lineNumbers(),
          foldGutter(),
          highlightSpecialChars(),
          drawSelection(),
          syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
          keymap.of([...searchKeymap, ...foldKeymap, ...defaultKeymap]),
          EditorState.readOnly.of(true),
          EditorView.editable.of(false),
          EditorView.contentAttributes.of({
            "aria-label": "File diff",
            tabindex: "0",
          }),
          language ?? [],
          unifiedMergeView({
            original: originalContent,
            mergeControls: false,
            highlightChanges: true,
            gutter: true,
            syntaxHighlightDeletions: true,
            collapseUnchanged: { margin: 3, minSize: 6 },
          }),
        ],
      }),
    });
    current = view;
    const release = props.registerCapabilities?.({
      search: editorSearchTarget(() => current ?? null),
    });
    return () => {
      release?.();
      current = undefined;
      view.destroy();
    };
  });

  createEffect(
    () => props.theme,
    (theme) => {
      current?.dispatch({ effects: themeSlot.reconfigure(theme) });
    },
  );

  return <div ref={host} class="terax-diff h-full" />;
}
