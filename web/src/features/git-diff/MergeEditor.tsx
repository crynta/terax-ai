import type { EditorTheme } from "@/core/commands";
import { useTheme } from "@/features/theme";
import { defaultKeymap } from "@codemirror/commands";
import {
  defaultHighlightStyle,
  foldGutter,
  foldKeymap,
  syntaxHighlighting,
} from "@codemirror/language";
import {
  diff,
  getOriginalDoc,
  originalDocChangeEffect,
  unifiedMergeView,
} from "@codemirror/merge";
import { searchKeymap } from "@codemirror/search";
import {
  ChangeSet,
  Compartment,
  EditorState,
  type Extension,
  type Text,
} from "@codemirror/state";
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
import { EDITOR_THEME_EXT } from "@/core/editor/themes";
import { createEffect, createMemo, onSettled, untrack } from "solid-js";

const DIFF_THEME = EditorView.theme({
  "&.cm-merge-b .cm-changedText, .cm-changedText": {
    background: "rgba(110, 200, 120, 0.20) !important",
    borderRadius: "3px",
    padding: "0 1px",
  },
  ".cm-deletedChunk .cm-deletedText, &.cm-merge-b .cm-deletedText": {
    background: "rgba(220, 90, 90, 0.22) !important",
    borderRadius: "3px",
    padding: "0 1px",
  },
  "&.cm-merge-b .cm-changedLine, .cm-changedLine, .cm-inlineChangedLine": {
    backgroundColor: "rgba(110, 200, 120, 0.05) !important",
  },
  ".cm-deletedChunk": {
    backgroundColor: "rgba(220, 90, 90, 0.05) !important",
    paddingTop: "1px",
    paddingBottom: "1px",
  },
  "&.cm-merge-b .cm-changedLineGutter, .cm-changedLineGutter": {
    background: "rgba(110, 200, 120, 0.55) !important",
  },
  ".cm-deletedLineGutter, &.cm-merge-a .cm-changedLineGutter": {
    background: "rgba(220, 90, 90, 0.5) !important",
  },
  ".cm-changeGutter": {
    width: "2px !important",
    paddingLeft: "0 !important",
  },
  ".cm-collapsedLines": {
    backgroundColor: "transparent",
    color: "var(--muted-foreground, #9ca3af)",
    fontSize: "10.5px",
    padding: "2px 8px",
    opacity: 0.7,
  },
});

type DiffContents = {
  originalContent: string;
  modifiedContent: string;
  language: Extension | null;
};

const themeSlot = new Compartment();
const dimensions = EditorView.theme({ "&": { height: "100%" } });

function edits(doc: Text, content: string) {
  const next = content.replace(/\r\n?/g, "\n");
  return ChangeSet.of(
    diff(doc.toString(), next, { scanLimit: 500 }).map((change) => ({
      from: change.fromA,
      to: change.toA,
      insert: next.slice(change.fromB, change.toB),
    })),
    doc.length,
  );
}

export function MergeEditor(props: {
  contents: DiffContents;
  editorTheme: EditorTheme;
}) {
  const appearance = useTheme();
  const theme = createMemo(() => {
    const mode = appearance.resolvedMode;
    const pair = appearance.activeTheme.editorTheme;
    const chosen =
      props.editorTheme === "auto"
        ? (pair?.[mode] ?? pair?.dark ?? pair?.light)
        : props.editorTheme;
    return chosen && Object.hasOwn(EDITOR_THEME_EXT, chosen)
      ? EDITOR_THEME_EXT[chosen as keyof typeof EDITOR_THEME_EXT]
      : EDITOR_THEME_EXT[mode === "dark" ? "atomone" : "github-light"];
  });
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
          DEFAULT_INDENT,
          dimensions,
          themeSlot.of(untrack(theme)),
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
          DIFF_THEME,
        ],
      }),
    });
    current = view;
    return () => {
      current = undefined;
      view.destroy();
    };
  });

  createEffect(theme, (extension) => {
    current?.dispatch({ effects: themeSlot.reconfigure(extension) });
  });

  createEffect(
    () => props.contents,
    (contents) => {
      const view = current;
      if (!view) return;
      const changes = edits(view.state.doc, contents.modifiedContent);
      const original = edits(
        getOriginalDoc(view.state),
        contents.originalContent,
      );
      if (changes.empty && original.empty) return;
      const scroll = view.scrollSnapshot().map(changes);
      const effects = scroll ? [scroll] : [];
      view.dispatch({
        changes,
        effects: original.empty
          ? effects
          : [...effects, originalDocChangeEffect(view.state, original)],
      });
    },
  );

  return <div ref={host} class="h-full" />;
}
