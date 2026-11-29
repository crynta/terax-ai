import { indentUnit } from "@codemirror/language";
import {
  type Extension,
  Prec,
  StateEffect,
  StateField,
} from "@codemirror/state";
import {
  Decoration,
  EditorView,
  keymap,
  ViewPlugin,
  type ViewUpdate,
  WidgetType,
} from "@codemirror/view";
import { normalizeIndent } from "@shared/modules/editor/lib/autocomplete/normalizeIndent";
import {
  type CompletionRequest,
  trimContext,
} from "@shared/modules/editor/lib/autocomplete/prompt";

export type InlineCompletionProvider = (
  request: CompletionRequest,
  signal: AbortSignal,
) => Promise<string>;

type Suggestion = { from: number; text: string };
const showSuggestion = StateEffect.define<Suggestion | null>();
const suggestion = StateField.define<Suggestion | null>({
  create: () => null,
  update(previous, transaction) {
    for (const effect of transaction.effects) {
      if (effect.is(showSuggestion)) return effect.value;
    }
    return transaction.docChanged || transaction.selection ? null : previous;
  },
});

class Ghost extends WidgetType {
  constructor(
    readonly text: string,
    readonly block = false,
  ) {
    super();
  }

  override eq(other: Ghost) {
    return this.text === other.text && this.block === other.block;
  }

  toDOM(view: EditorView) {
    const element = view.dom.ownerDocument.createElement(
      this.block ? "div" : "span",
    );
    element.className = this.block
      ? "cm-ai-ghost cm-ai-ghost-block"
      : "cm-ai-ghost";
    element.setAttribute("aria-hidden", "true");
    element.textContent = this.text;
    return element;
  }
}

const ghosts = EditorView.decorations.compute([suggestion], (state) => {
  const ghost = state.field(suggestion);
  if (!ghost) return Decoration.none;
  const newline = ghost.text.indexOf("\n");
  if (newline === -1) {
    return Decoration.set(
      Decoration.widget({ widget: new Ghost(ghost.text), side: 1 }).range(
        ghost.from,
      ),
    );
  }

  const line = state.doc.lineAt(ghost.from);
  const trailingText = state.doc.sliceString(ghost.from, line.to);
  const firstLine = ghost.text.slice(0, newline);
  const widget = new Ghost(firstLine);
  // Keep closing punctuation after the last continuation line, where it will
  // land when the preview is inserted.
  const inline = trailingText
    ? Decoration.replace({ widget }).range(ghost.from, line.to)
    : Decoration.widget({ widget, side: 1 }).range(ghost.from);
  const block = Decoration.widget({
    widget: new Ghost(ghost.text.slice(newline + 1) + trailingText, true),
    side: 1,
    block: true,
  }).range(line.to);
  return Decoration.set([inline, block], true);
});

const ghostTheme = EditorView.theme({
  ".cm-ai-ghost": {
    opacity: "0.45",
    fontStyle: "italic",
    pointerEvents: "none",
  },
  ".cm-ai-ghost-block": { whiteSpace: "pre", overflowX: "hidden" },
});

function completionText(
  raw: string,
  request: CompletionRequest,
  lineSuffix: string,
) {
  const fenced = raw.match(/^```[\w-]*\r?\n([\s\S]*?)\r?\n```\s*$/);
  let text = (fenced?.[1] ?? raw)
    .replaceAll("\r\n", "\n")
    .replace(/^<\|cursor\|>/, "");
  const token = request.prefix.match(/[\w$]+$/)?.[0] ?? "";
  for (let size = Math.min(token.length, text.length); size > 0; size--) {
    if (text.startsWith(token.slice(-size))) {
      text = text.slice(size);
      break;
    }
  }
  const lines = text.split("\n", /^[\s)\]};,]*$/.test(lineSuffix) ? 6 : 1);
  text = lines.join("\n");
  for (
    let size = Math.min(text.length, request.suffix.length);
    size > 0;
    size--
  ) {
    if (text.endsWith(request.suffix.slice(0, size))) {
      text = text.slice(0, -size);
      break;
    }
  }
  const linePrefix = request.prefix.slice(request.prefix.lastIndexOf("\n") + 1);
  if (/^[ \t]+$/.test(linePrefix) && text.startsWith(linePrefix)) {
    text = text.slice(linePrefix.length);
  }
  if (text.trim() === linePrefix.trim()) return "";
  const normalizeWhitespace = (value: string) =>
    value.replace(/\s+/g, " ").trim();
  const normalized = normalizeWhitespace(text);
  if (
    normalized.length >= 24 &&
    normalizeWhitespace(request.prefix.slice(-2400)).includes(normalized)
  )
    return "";
  const multilined = text.includes("\n");
  const startsBlock =
    /(?:[{[(]|=>)\s*$/.test(linePrefix) && (multilined || /^[ \t]/.test(text));
  const afterStatement =
    /;\s*$/.test(linePrefix) && (multilined || /^[}\])]/.test(text));
  if (text && !text.startsWith("\n") && (startsBlock || afterStatement)) {
    text = `\n${text}`;
  }
  return normalizeIndent(text.trimEnd(), request.indentUnit ?? "  ");
}

export function createInlineCompletion(options: {
  request: InlineCompletionProvider;
  trigger: () => "auto" | "manual";
  path: () => string | null;
  language: () => string | null;
}): { extension: Extension; trigger: (view: EditorView) => boolean } {
  const driver = ViewPlugin.fromClass(
    class {
      private timer: ReturnType<typeof setTimeout> | undefined;
      private pending: AbortController | undefined;

      constructor(readonly view: EditorView) {}

      update(update: ViewUpdate) {
        if (
          !(update.docChanged || update.selectionSet || update.state.readOnly)
        )
          return;
        this.cancel();
        if (
          update.state.readOnly ||
          options.trigger() !== "auto" ||
          !update.docChanged ||
          update.state.field(suggestion, false)
        )
          return;
        const accepted = update.transactions.some((tr) =>
          tr.isUserEvent("input.complete.ai"),
        );
        const typed = update.transactions.some(
          (tr) => tr.isUserEvent("input") && !tr.isUserEvent("input.complete"),
        );
        if (!accepted && !typed) return;
        this.timer = setTimeout(
          () => {
            this.timer = undefined;
            this.request(false);
          },
          accepted ? 80 : 350,
        );
      }

      cancel() {
        const hadRequest =
          this.timer !== undefined || this.pending !== undefined;
        clearTimeout(this.timer);
        this.timer = undefined;
        const pending = this.pending;
        this.pending = undefined;
        pending?.abort();
        return hadRequest;
      }

      destroy() {
        this.cancel();
      }

      request(manual: boolean): boolean {
        this.cancel();
        if (!manual && options.trigger() !== "auto") return false;
        const { state } = this.view;
        const selection = state.selection.main;
        if (state.readOnly || !selection.empty) return false;
        const from = selection.from;
        const { prefix, suffix } = trimContext(
          state.doc.sliceString(Math.max(0, from - 4000), from),
          state.doc.sliceString(from, Math.min(state.doc.length, from + 2000)),
        );
        if (
          !manual &&
          (prefix.replace(/\s/g, "").length < 2 || /^[\w$]/.test(suffix))
        ) {
          return false;
        }

        const request = {
          prefix,
          suffix,
          language: options.language(),
          filename: options.path(),
          indentUnit: state.facet(indentUnit),
        };
        const controller = new AbortController();
        this.pending = controller;
        void this.complete(controller, request, state.doc, from);
        return true;
      }

      private async complete(
        controller: AbortController,
        request: CompletionRequest,
        doc: EditorView["state"]["doc"],
        from: number,
      ) {
        try {
          const raw = await options.request(request, controller.signal);
          const { state } = this.view;
          const cursor = state.selection.main;
          if (
            controller.signal.aborted ||
            state.readOnly ||
            state.doc !== doc ||
            !cursor.empty ||
            cursor.from !== from ||
            request.filename !== options.path() ||
            request.language !== options.language()
          )
            return;

          const text = completionText(
            raw,
            request,
            doc.sliceString(from, doc.lineAt(from).to),
          );
          this.view.dispatch({
            effects: showSuggestion.of(text ? { from, text } : null),
          });
        } catch {
          // Completion is optional and should not interrupt editing.
        } finally {
          if (this.pending === controller) this.pending = undefined;
        }
      }
    },
  );

  return {
    extension: [
      suggestion,
      ghosts,
      ghostTheme,
      driver,
      Prec.highest(
        keymap.of([
          {
            key: "Tab",
            run(view) {
              const ghost = view.state.field(suggestion);
              if (!ghost || view.state.readOnly) return false;
              view.dispatch({
                changes: { from: ghost.from, insert: ghost.text },
                selection: { anchor: ghost.from + ghost.text.length },
                userEvent: "input.complete.ai",
              });
              return true;
            },
          },
          {
            key: "Mod-ArrowRight",
            run(view) {
              const ghost = view.state.field(suggestion);
              if (!ghost || view.state.readOnly) return false;
              const word =
                ghost.text.match(/^\s*(?:[\w$]+|[^\w\s$]+)/)?.[0] ?? ghost.text;
              const from = ghost.from + word.length;
              const text = ghost.text.slice(word.length);
              view.dispatch({
                changes: { from: ghost.from, insert: word },
                selection: { anchor: from },
                effects: showSuggestion.of(text ? { from, text } : null),
                userEvent: "input.complete.ai",
              });
              return true;
            },
          },
          {
            key: "Escape",
            run(view) {
              const canceled = view.plugin(driver)?.cancel() ?? false;
              if (!view.state.field(suggestion)) return canceled;
              view.dispatch({ effects: showSuggestion.of(null) });
              return true;
            },
          },
        ]),
      ),
    ],
    trigger: (view) => view.plugin(driver)?.request(true) ?? false,
  };
}
