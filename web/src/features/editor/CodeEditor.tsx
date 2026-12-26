import {
  acceptCompletion,
  autocompletion,
  closeBrackets,
  closeBracketsKeymap,
  completionKeymap,
} from "@codemirror/autocomplete";
import {
  defaultKeymap,
  history,
  historyKeymap,
  indentWithTab,
} from "@codemirror/commands";
import {
  bracketMatching,
  foldKeymap,
  indentOnInput,
} from "@codemirror/language";
import { lintKeymap } from "@codemirror/lint";
import { gotoLine, highlightSelectionMatches } from "@codemirror/search";
import {
  Annotation,
  Compartment,
  EditorState,
  type Extension,
  Prec,
  Transaction,
} from "@codemirror/state";
import {
  dropCursor,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  keymap,
  rectangularSelection,
} from "@codemirror/view";
import { vim } from "@replit/codemirror-vim";
import {
  buildSharedExtensions,
  indentCompartment,
  indentExtension,
  languageCompartment,
  vimCompartment,
  wordWrapExtension,
  wrapCompartment,
} from "@/core/editor/extensions";
import { editorSearch } from "@/features/editor/EditorSearchPanel";
import { detectIndentUnit } from "@/features/editor/lib/indent";
import {
  resolveLanguage,
  resolveLanguageSync,
} from "@/features/editor/lib/languageResolver";
import {
  initVimGlobals,
  vimHandlersExtension,
} from "@/features/editor/lib/vim";
import { createEffect, createSignal, untrack } from "solid-js";
import {
  defaultEditorPreferences,
  type EditorPreferences,
} from "./editorPreferences";
import { createEditorSource, type EditorSource } from "./editorSource";

export { SYNTAX_MAX_BYTES } from "./editorSource";

const externalContent = Annotation.define<boolean>();
const supplemental = new Compartment();
const theme = new Compartment();
const readOnly = new Compartment();
const editorSetup: Extension = [
  history(),
  dropCursor(),
  EditorState.allowMultipleSelections.of(true),
  indentOnInput(),
  bracketMatching(),
  closeBrackets(),
  autocompletion(),
  rectangularSelection(),
  highlightSelectionMatches(),
  keymap.of([
    ...closeBracketsKeymap,
    ...defaultKeymap,
    ...historyKeymap,
    ...foldKeymap,
    ...completionKeymap,
    ...lintKeymap,
  ]),
];
const editing: Extension = [
  highlightActiveLineGutter(),
  highlightActiveLine(),
  keymap.of([indentWithTab]),
];
const noExtension: Extension = [];

export type CodeEditorProps = EditorSource & {
  /** Initial text and subsequent externally supplied snapshots. */
  content: string;
  ariaLabel?: string;
  readOnly?: boolean;
  preferences?: EditorPreferences;
  extension?: Extension | null;
  onChange?: (text: string) => void;
  onSave?: () => void | Promise<void>;
  onClose?: () => void;
  onLanguageChange?: (languageId: string | null) => void;
  onViewChange?: (view: EditorView | null) => void;
};

function vimMode(enabled: boolean): Extension {
  if (!enabled) return [];
  initVimGlobals();
  return Prec.highest(vim());
}

function readOnlyMode(enabled: boolean): Extension {
  return [
    EditorState.readOnly.of(enabled),
    EditorView.editable.of(!enabled),
    enabled ? EditorView.contentAttributes.of({ tabindex: "0" }) : editing,
  ];
}

function fallbackLanguage(path: string) {
  const name = path.split(/[\\/]/).at(-1) ?? "";
  const dot = name.lastIndexOf(".");
  return dot >= 0 ? name.slice(dot + 1).toLowerCase() || null : null;
}

export function CodeEditor(props: CodeEditorProps) {
  let host!: HTMLDivElement;
  let current: EditorView | null = null;
  let viewContent: string | undefined;
  const { path, languagePath } = createEditorSource(props);
  const [view, setView] = createSignal<EditorView | null>(null);
  const preferences = () => props.preferences ?? defaultEditorPreferences;
  const save = () => {
    if (!props.readOnly) void props.onSave?.();
  };

  createEffect(
    () => path(),
    () => {
      // Seed the view once per path. The effects below update the live view.
      const { prefs, isReadOnly, content, extension } = untrack(() => ({
        prefs: preferences(),
        isReadOnly: props.readOnly ?? false,
        content: props.content,
        extension: props.extension,
      }));
      viewContent = content;
      const editor = new EditorView({
        parent: host,
        state: EditorState.create({
          doc: content,
          extensions: [
            editorSetup,
            readOnly.of(readOnlyMode(isReadOnly)),
            theme.of(prefs.theme),
            vimCompartment.of(vimMode(prefs.vimMode && !isReadOnly)),
            EditorView.contentAttributes.of({
              "aria-label": props.ariaLabel ?? "File editor",
            }),
            vimHandlersExtension(() => ({
              save,
              close: () => props.onClose?.(),
            })),
            wrapCompartment.of(
              wordWrapExtension(isReadOnly ? null : prefs.wrapColumn),
            ),
            ...buildSharedExtensions(),
            editorSearch,
            indentCompartment.of(
              isReadOnly
                ? noExtension
                : indentExtension(detectIndentUnit(content)),
            ),
            languageCompartment.of(noExtension),
            Prec.highest(keymap.of([{ key: "Tab", run: acceptCompletion }])),
            supplemental.of(extension ?? noExtension),
            keymap.of([
              {
                key: "Mod-s",
                preventDefault: true,
                run: () => {
                  save();
                  return true;
                },
              },
              { key: "Ctrl-g", run: gotoLine },
            ]),
            EditorView.updateListener.of((update) => {
              if (
                update.docChanged &&
                !update.transactions.some((tr) =>
                  tr.annotation(externalContent),
                )
              ) {
                const onChange = props.onChange;
                viewContent = onChange
                  ? update.state.doc.toString()
                  : undefined;
                if (viewContent !== undefined) onChange?.(viewContent);
              }
            }),
          ],
        }),
      });
      current = editor;
      setView(editor);
      untrack(() => props.onViewChange?.(editor));
      return () => {
        current = null;
        untrack(() => props.onViewChange?.(null));
        editor.destroy();
      };
    },
  );

  createEffect(
    () => [view(), props.content] as const,
    ([editor, content]) => {
      // A renamed file can receive its retained draft as the new view mounts.
      if (!editor || editor !== current || content === viewContent) return;
      const doc = editor.state.toText(content);
      viewContent = content;
      if (editor.state.doc.eq(doc)) return;
      editor.dispatch({
        changes: { from: 0, to: editor.state.doc.length, insert: doc },
        annotations: [
          externalContent.of(true),
          Transaction.addToHistory.of(false),
        ],
        effects: indentCompartment.reconfigure(
          editor.state.readOnly
            ? noExtension
            : indentExtension(detectIndentUnit(content)),
        ),
      });
    },
  );

  createEffect(
    () =>
      [
        view(),
        preferences().theme,
        preferences().wrapColumn,
        preferences().vimMode,
        props.readOnly ?? false,
        props.extension,
      ] as const,
    (
      [editor, editorTheme, wrapColumn, useVim, isReadOnly, extension],
      previous,
    ) => {
      if (!editor || editor !== current || previous?.[0] !== editor) return;
      const effects = [
        ...(editorTheme !== previous[1]
          ? [theme.reconfigure(editorTheme)]
          : []),
        ...(wrapColumn !== previous[2] || isReadOnly !== previous[4]
          ? [
              wrapCompartment.reconfigure(
                wordWrapExtension(isReadOnly ? null : wrapColumn),
              ),
            ]
          : []),
        ...(useVim !== previous[3] || isReadOnly !== previous[4]
          ? [vimCompartment.reconfigure(vimMode(useVim && !isReadOnly))]
          : []),
        ...(isReadOnly !== previous[4]
          ? [
              readOnly.reconfigure(readOnlyMode(isReadOnly)),
              indentCompartment.reconfigure(
                isReadOnly
                  ? noExtension
                  : indentExtension(
                      detectIndentUnit(editor.state.doc.toString()),
                    ),
              ),
            ]
          : []),
        ...(extension !== previous[5]
          ? [supplemental.reconfigure(extension ?? noExtension)]
          : []),
      ];
      if (effects.length > 0) editor.dispatch({ effects });
    },
  );

  createEffect(
    () => [view(), languagePath()] as const,
    ([editor, path]) => {
      if (!editor || editor !== current) return;
      const setLanguage = (extension: Extension, id: string | null) => {
        if (editor !== current) return;
        if (languageCompartment.get(editor.state) !== extension) {
          editor.dispatch({
            effects: languageCompartment.reconfigure(extension),
          });
        }
        props.onLanguageChange?.(id);
      };
      if (path === null) {
        setLanguage(noExtension, null);
        return;
      }
      const cached = resolveLanguageSync(path);
      if (cached) {
        setLanguage(cached.ext, cached.id || fallbackLanguage(path));
        return;
      }
      setLanguage(noExtension, null);
      let disposed = false;
      void resolveLanguage(path).then(
        (result) => {
          if (!disposed)
            setLanguage(
              result?.ext ?? noExtension,
              result?.id || fallbackLanguage(path),
            );
        },
        () => {
          if (!disposed) setLanguage(noExtension, fallbackLanguage(path));
        },
      );
      return () => {
        disposed = true;
      };
    },
  );

  return (
    <div
      class={["flex h-full min-h-0 flex-col", !props.readOnly && "zoom-exempt"]}
    >
      <div
        ref={host}
        class={
          props.readOnly
            ? "h-full"
            : "terax-code-editor flex-1 min-h-0 overflow-hidden"
        }
        style={{ "--editor-font-size": `${preferences().fontSize}px` }}
      />
    </div>
  );
}
