import { createEditorSearch } from "@/features/editor/lib/editorSearch";
import { FindBar } from "@/features/search/FindBar";
import { openSearchPanel, search } from "@codemirror/search";
import type { EditorView, Panel } from "@codemirror/view";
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
      if (!field) return openSearchPanel(current);
      field.focus({ preventScroll: true });
      field.select();
    },
  };
}

function createPanel(view: EditorView): Panel {
  const dom = document.createElement("div");
  dom.className = "terax-editor-find flex justify-end pb-2";
  const session = createEditorSearch(view);
  let dispose: (() => void) | undefined;
  return {
    dom,
    top: true,
    mount() {
      dispose = render(
        () => (
          <FindBar
            label={session.readOnly() ? "Find in diff" : "Find in file"}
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

export const editorSearch = search({ top: true, createPanel });
