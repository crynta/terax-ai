import {
  type EditorState,
  Prec,
  StateEffect,
  StateField,
} from "@codemirror/state";
import {
  EditorView,
  keymap,
  showTooltip,
  type Tooltip,
  type TooltipView,
  ViewPlugin,
} from "@codemirror/view";
import Clock01Icon from "@hugeicons/core-free-icons/Clock01Icon";
import { hugeIcon } from "./completionIcons";
import { createPointerIntent, trackPointer } from "./pointerIntent";

type Fetcher = (query: string, limit: number) => Promise<string[]>;

type HistoryState = { items: string[]; index: number };

// Each pending lookup has its own identity, even when the query repeats.
const pending = (): HistoryState => ({ items: [], index: 0 });
const LIMIT = 200;
const REFILTER_MS = 60;

const setHistory = StateEffect.define<HistoryState | null>();

const historyField = StateField.define<HistoryState | null>({
  create: () => null,
  update(value, tr) {
    if (tr.state.readOnly) return null;
    for (const e of tr.effects) if (e.is(setHistory)) return e.value;
    return value && tr.docChanged ? pending() : value;
  },
  provide: (f) =>
    showTooltip.from(f, (s) => (s?.items.length ? TOOLTIP : null)),
});

export function historyOpen(state: EditorState): boolean {
  return !!state.field(historyField, false);
}

function dispatch(view: EditorView, next: HistoryState | null) {
  view.dispatch({ effects: setHistory.of(next) });
}

function acceptIndex(view: EditorView, i: number) {
  const cmd = view.state.field(historyField, false)?.items[i];
  if (cmd == null) {
    dispatch(view, null);
    return;
  }
  const insert = view.state.toText(cmd);
  view.dispatch({
    changes: { from: 0, to: view.state.doc.length, insert },
    selection: { anchor: insert.length },
    effects: setHistory.of(null),
  });
  view.focus();
}

const TOOLTIP: Tooltip = {
  pos: 0,
  above: true,
  strictSide: true,
  arrow: false,
  create: historyTooltipView,
};

function historyTooltipView(view: EditorView): TooltipView {
  const dom = document.createElement("div");
  dom.className = "cm-history-popover";
  const list = document.createElement("div");
  list.className = "cm-history-list";
  list.setAttribute("role", "listbox");
  list.setAttribute("aria-label", "Command history");
  const footer = document.createElement("div");
  footer.className = "cm-history-footer";
  footer.textContent = "↑↓ navigate · ↵ insert · Esc close";
  dom.append(list, footer);

  const items = view.state.field(historyField)?.items ?? [];
  const pointerMoved = createPointerIntent();
  items.forEach((cmd, i) => {
    const row = document.createElement("div");
    row.className = "cm-history-item";
    row.setAttribute("role", "option");
    const icon = hugeIcon(Clock01Icon, 12);
    icon.classList.add("cm-history-icon");
    const text = document.createElement("span");
    text.className = "cm-history-text";
    text.textContent = cmd;
    row.append(icon, text);
    row.addEventListener("mousedown", (e) => {
      if (
        e.button !== 0 ||
        view.state.field(historyField, false)?.items !== items
      )
        return;
      e.preventDefault();
      acceptIndex(view, i);
    });
    row.addEventListener("mousemove", (e) => {
      if (!pointerMoved(e.clientX, e.clientY)) return;
      const cur = view.state.field(historyField, false);
      if (cur?.items === items && cur.index !== i) {
        dispatch(view, { ...cur, index: i });
      }
    });
    list.appendChild(row);
  });

  let active: Element | undefined;
  const select = () => {
    const h = view.state.field(historyField);
    if (!h || active === list.children[h.index]) return;
    active?.removeAttribute("aria-selected");
    active = list.children[h.index];
    active.setAttribute("aria-selected", "true");
    active.scrollIntoView({ block: "nearest" });
  };
  return { dom, mount: select, update: select };
}

export function historyPopover(fetch: Fetcher) {
  trackPointer();

  const lookups = ViewPlugin.define((view) => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let disposed = false;

    const load = (request: HistoryState) => {
      void fetch(view.state.doc.toString(), LIMIT).then((items) => {
        if (disposed || view.state.field(historyField, false) !== request)
          return;
        dispatch(
          view,
          items.length && view.hasFocus ? { items, index: 0 } : null,
        );
      });
    };

    return {
      update({ state, startState, docChanged }) {
        const h = state.field(historyField);
        if (h === startState.field(historyField)) return;
        clearTimeout(timer);
        if (h?.items.length !== 0) return;
        if (docChanged) timer = setTimeout(() => load(h), REFILTER_MS);
        else load(h);
      },
      destroy() {
        disposed = true;
        clearTimeout(timer);
      },
    };
  });

  const upOrOpen = (view: EditorView): boolean => {
    const h = view.state.field(historyField);
    if (h) {
      if (h.index < h.items.length - 1)
        dispatch(view, { ...h, index: h.index + 1 });
      return true;
    }
    const head = view.state.selection.main.head;
    if (view.state.readOnly || view.state.doc.lineAt(head).number !== 1)
      return false;
    dispatch(view, pending());
    return true;
  };

  const downOrClose = (view: EditorView): boolean => {
    const h = view.state.field(historyField);
    if (!h) return false;
    if (h.index === 0) dispatch(view, null);
    else dispatch(view, { ...h, index: h.index - 1 });
    return true;
  };

  const accept = (view: EditorView): boolean => {
    const h = view.state.field(historyField);
    if (!h) return false;
    acceptIndex(view, h.index);
    return true;
  };

  const dismiss = (view: EditorView): boolean => {
    if (!historyOpen(view.state)) return false;
    dispatch(view, null);
    return true;
  };

  return [
    historyField,
    lookups,
    EditorView.focusChangeEffect.of((state, focus) =>
      !focus && historyOpen(state) ? setHistory.of(null) : null,
    ),
    Prec.highest(
      keymap.of([
        { key: "ArrowUp", run: upOrOpen },
        { key: "ArrowDown", run: downOrClose },
        { key: "Enter", run: accept },
        { key: "Escape", run: dismiss },
      ]),
    ),
  ];
}
