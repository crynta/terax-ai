import { createEditorSearch } from "@/features/editor/lib/editorSearch";
import { FindBar } from "@/features/search/FindBar";
import { openSearchPanel, search, searchKeymap } from "@codemirror/search";
import { type EditorView, keymap, type Panel } from "@codemirror/view";
import { render } from "@solidjs/web";

export function editorSearchTarget(view: () => EditorView | null) {
  return {
    kind: "editor" as const,
    focus: () => view()?.focus(),
    open() {
      const current = view();
      if (!current) return;
      const field = current.dom.querySelector<HTMLInputElement>(
        "[data-find-bar] [main-field]",
      );
      if (!field || current.hasFocus) return openSearchPanel(current);
      field.focus({ preventScroll: true });
      field.select();
    },
  };
}

function createPanel(view: EditorView, scope: string): Panel {
  const dom = document.createElement("div");
  dom.className = "terax-editor-find flex min-h-0 justify-end pb-2";
  const session = createEditorSearch(view);
  let dispose: (() => void) | undefined;
  return {
    dom,
    top: true,
    mount() {
      dispose = render(
        () => (
          <FindBar
            label={`Find in ${scope}`}
            emptyMessage={
              scope === "file" ? undefined : `No matches in ${scope}`
            }
            query={session.query().search}
            matches={session.matches()}
            onQuery={(search) => session.change({ search })}
            onNavigate={session.navigate}
            onClose={session.close}
            editor={session}
          />
        ),
        dom,
      );
    },
    update: session.update,
    destroy: () => dispose?.(),
  };
}

export function searchIn(scope: "file" | "modified file") {
  return [
    search({ top: true, createPanel: (view) => createPanel(view, scope) }),
    keymap.of(searchKeymap.filter(({ run }) => run !== openSearchPanel)),
  ];
}

export const editorSearch = searchIn("file");
