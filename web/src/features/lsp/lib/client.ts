import { highlightingFor, indentUnit, language } from "@codemirror/language";
import {
  type Extension,
  StateEffect,
  StateField,
  type Text,
} from "@codemirror/state";
import {
  Decoration,
  type DecorationSet,
  EditorView,
  keymap,
  ViewPlugin,
} from "@codemirror/view";
import { highlightCode } from "@lezer/highlight";
import {
  LanguageServerClient,
  languageServerPlugin,
  renameSymbol,
  SynchronizationMethod,
} from "codemirror-languageserver";
import {
  type LocationItem,
  locationsPanel,
  openLocationsPanel,
} from "./locationsPanel";
import { fileUriToPath, pathToFileUri } from "./uri";

export { languageServerWithTransport } from "codemirror-languageserver";

type LspPos = { line: number; character: number };
type LspRange = { start: LspPos };

type LspLocation = { uri: string; range: LspRange };
type LspLocationLink = {
  targetUri: string;
  targetRange: LspRange;
  targetSelectionRange?: LspRange;
};
type DefinitionResult =
  | LspLocation
  | LspLocation[]
  | LspLocationLink[]
  | null
  | undefined;

function normalizeLocations(result: DefinitionResult): LspLocation[] {
  if (!result) return [];
  const list = Array.isArray(result) ? result : [result];
  const out: LspLocation[] = [];
  for (const loc of list) {
    if ("uri" in loc) {
      out.push(loc);
    } else if (loc.targetUri) {
      out.push({
        uri: loc.targetUri,
        range: loc.targetSelectionRange ?? loc.targetRange,
      });
    }
  }
  return out;
}

function offsetOf(doc: Text, pos: LspPos): number {
  if (pos.line >= doc.lines) return doc.length;
  const line = doc.line(pos.line + 1);
  return Math.min(line.from + pos.character, line.to);
}

export type LspFormatResult = "done" | "unsupported";

// The lib's formatDocument command fires and forgets; save needs to await
// the edits before writing to disk. "unsupported" surfaces servers that
// simply have no formatter (pyright) so the UI can say so instead of
// silently doing nothing.
export async function formatDocumentAndWait(
  view: EditorView,
): Promise<LspFormatResult> {
  const plugin = view.plugin(languageServerPlugin);
  if (!plugin) return "unsupported";
  const { client } = plugin;
  if (!client.ready || !client.capabilities?.documentFormattingProvider) {
    return "unsupported";
  }
  const doc = view.state.doc;
  const edits = await client.textDocumentFormatting({
    textDocument: { uri: plugin.documentUri },
    options: {
      tabSize: view.state.tabSize,
      insertSpaces: view.state.facet(indentUnit) !== "\t",
    },
  });
  if (!edits || edits.length === 0) return "done";
  // Edits are offsets into the requested snapshot; typing during the
  // round-trip would corrupt the document.
  if (view.state.doc !== doc) return "done";
  view.dispatch({
    changes: edits.map((e) => ({
      from: offsetOf(doc, e.range.start),
      to: offsetOf(doc, e.range.end),
      insert: e.newText,
    })),
  });
  return "done";
}

function highlightBlock(el: HTMLElement, view: EditorView): void {
  const lang = view.state.facet(language);
  const code = el.textContent;
  if (!lang || !code) return;
  const frag = document.createDocumentFragment();
  highlightCode(
    code,
    lang.parser.parse(code),
    { style: (tags) => highlightingFor(view.state, tags) },
    (text, classes) => {
      if (!classes) {
        frag.appendChild(document.createTextNode(text));
        return;
      }
      const span = document.createElement("span");
      span.className = classes;
      span.textContent = text;
      frag.appendChild(span);
    },
    () => frag.appendChild(document.createTextNode("\n")),
  );
  el.replaceChildren(frag);
}

// Tooltip docs arrive as plain markdown-rendered code; tokenize them with
// the file's own parser so signatures match the editor theme. Tooltips are
// direct children of the editor DOM, so the outer observer never fires on
// typing; the subtree observer lives only while a tooltip is mounted.
const hoverCodeHighlight = ViewPlugin.define((view) => {
  const seen = new WeakSet<HTMLElement>();
  const inner = new Map<Element, MutationObserver>();

  const scan = (root: Element) => {
    const blocks = root.querySelectorAll<HTMLElement>(
      ".documentation pre code",
    );
    for (const el of blocks) {
      if (seen.has(el)) continue;
      seen.add(el);
      highlightBlock(el, view);
    }
  };

  const outer = new MutationObserver((muts) => {
    for (const m of muts) {
      for (const node of m.addedNodes) {
        if (
          !(node instanceof Element) ||
          !node.classList.contains("cm-tooltip")
        ) {
          continue;
        }
        scan(node);
        const ob = new MutationObserver(() => scan(node));
        ob.observe(node, { childList: true, subtree: true });
        inner.set(node, ob);
      }
      for (const node of m.removedNodes) {
        if (!(node instanceof Element)) continue;
        inner.get(node)?.disconnect();
        inner.delete(node);
      }
    }
  });
  outer.observe(view.dom, { childList: true });

  return {
    destroy: () => {
      outer.disconnect();
      for (const ob of inner.values()) ob.disconnect();
      inner.clear();
    },
  };
});

const setLinkRange = StateEffect.define<{ from: number; to: number } | null>();
const linkMark = Decoration.mark({ class: "cm-lsp-link" });

const linkField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(deco, tr) {
    for (const e of tr.effects) {
      if (e.is(setLinkRange)) {
        return e.value
          ? Decoration.set([linkMark.range(e.value.from, e.value.to)])
          : Decoration.none;
      }
    }
    return tr.docChanged ? Decoration.none : deco;
  },
  provide: (f) => EditorView.decorations.from(f),
});

function currentLink(view: EditorView): { from: number; to: number } | null {
  const iter = view.state.field(linkField).iter();
  return iter.value ? { from: iter.from, to: iter.to } : null;
}

function updateLink(view: EditorView, event: MouseEvent | null): void {
  const prev = currentLink(view);
  let next: { from: number; to: number } | null = null;
  if (event && (event.metaKey || event.ctrlKey)) {
    const pos = view.posAtCoords({ x: event.clientX, y: event.clientY });
    if (pos != null) next = view.state.wordAt(pos);
  }
  if (prev?.from === next?.from && prev?.to === next?.to) return;
  view.dispatch({ effects: setLinkRange.of(next) });
}

// Cmd/Ctrl-hover underlines the symbol under the pointer, matching the
// mod-click go-to-definition affordance.
const linkHover: Extension = [
  linkField,
  EditorView.domEventHandlers({
    mousemove: (event, view) => updateLink(view, event),
    keyup: (event, view) => {
      if (event.key === "Meta" || event.key === "Control") {
        updateLink(view, null);
      }
    },
    mouseleave: (_e, view) => updateLink(view, null),
  }),
  EditorView.theme({
    ".cm-lsp-link": {
      textDecoration: "underline",
      textUnderlineOffset: "2.5px",
      color: "var(--primary)",
      cursor: "pointer",
    },
  }),
];

export function lspInteractions(opts: {
  client: Pick<
    TeraxLspClient,
    "textDocumentDefinition" | "textDocumentReferences"
  >;
  documentUri: string;
  rootPath: string;
  onExternal?: (path: string, line: number, column: number) => void;
}): Extension {
  const documentPath = fileUriToPath(opts.documentUri);
  const root = opts.rootPath.endsWith("/")
    ? opts.rootPath
    : `${opts.rootPath}/`;
  const navigate = (view: EditorView, item: LocationItem): void => {
    const { path, line, character } = item;
    if (path !== documentPath) {
      opts.onExternal?.(path, line + 1, character + 1);
      return;
    }
    const row = view.state.doc.line(Math.min(line + 1, view.state.doc.lines));
    const target = Math.min(row.from + character, row.to);
    view.dispatch({
      selection: { anchor: target },
      effects: EditorView.scrollIntoView(target, { y: "center" }),
    });
    view.focus();
  };

  const showResults = (
    view: EditorView,
    title: string,
    locs: LspLocation[],
  ): void => {
    if (locs.length === 0) return;
    const byLoc = new Map<string, LocationItem>();
    for (const loc of locs) {
      const path = fileUriToPath(loc.uri);
      if (!path) continue;
      const { line, character } = loc.range.start;
      const label = path.startsWith(root) ? path.slice(root.length) : path;
      byLoc.set(`${path}:${line}:${character}`, {
        path,
        line,
        character,
        label,
      });
    }
    const items = [...byLoc.values()];
    if (items.length === 0) return;
    if (items.length === 1) {
      navigate(view, items[0]);
      return;
    }
    items.sort(
      (a, b) =>
        a.label.localeCompare(b.label) ||
        a.line - b.line ||
        a.character - b.character,
    );
    openLocationsPanel(view, {
      title,
      items,
      onPick: (item) => navigate(view, item),
    });
  };

  const positionAt = (view: EditorView, pos: number) => {
    const line = view.state.doc.lineAt(pos);
    return { line: line.number - 1, character: pos - line.from };
  };

  // A late definition must not displace a newer lookup or reopen a hidden tab.
  let latest = 0;
  const lookup = async (
    view: EditorView,
    pos: number,
    title: "Definitions" | "References",
  ): Promise<void> => {
    const request = ++latest;
    const doc = view.state.doc;
    const params = {
      textDocument: { uri: opts.documentUri },
      position: positionAt(view, pos),
    };
    let result: DefinitionResult;
    try {
      result =
        title === "Definitions"
          ? await opts.client.textDocumentDefinition(params)
          : await opts.client.textDocumentReferences({
              ...params,
              context: { includeDeclaration: true },
            });
    } catch {
      return;
    }
    if (request !== latest || !view.dom.isConnected || doc !== view.state.doc)
      return;
    showResults(view, title, normalizeLocations(result));
  };

  return [
    locationsPanel,
    hoverCodeHighlight,
    linkHover,
    keymap.of([
      {
        key: "F12",
        preventDefault: true,
        run: (view) => {
          void lookup(view, view.state.selection.main.head, "Definitions");
          return true;
        },
      },
      {
        key: "Shift-F12",
        preventDefault: true,
        run: (view) => {
          void lookup(view, view.state.selection.main.head, "References");
          return true;
        },
      },
      {
        key: "F2",
        preventDefault: true,
        run: renameSymbol,
      },
      {
        key: "Shift-Alt-f",
        preventDefault: true,
        run: (view) => {
          void formatDocumentAndWait(view);
          return true;
        },
      },
    ]),
    EditorView.domEventHandlers({
      blur: () => {
        latest++;
      },
      mousedown: (event, view) => {
        if (!(event.metaKey || event.ctrlKey) || event.button !== 0) {
          return false;
        }
        const pos = view.posAtCoords({ x: event.clientX, y: event.clientY });
        if (pos == null) return false;
        void lookup(view, pos, "Definitions");
        return true;
      },
    }),
  ];
}

type RawRpc = {
  notify(method: string, params: unknown): Promise<void>;
  request(method: string, params: unknown, timeout: number): Promise<unknown>;
};

// The lib's notify/request maps omit didClose, didSave and the
// shutdown/exit handshake; servers need all three for correct lifecycle.
export class TeraxLspClient extends LanguageServerClient {
  static hostPid: number | null = null;

  // The lib omits the publishDiagnostics capability and servers like
  // typescript-language-server push no diagnostics without it. processId
  // enables the server-side parent watchdog.
  protected override getInitializeParams() {
    const params = super.getInitializeParams();
    params.processId = TeraxLspClient.hostPid;
    // The transport acknowledges registrations but the editor only reads
    // providers from initialize. Otherwise Ruff registers formatting later.
    const { textDocument, workspace } = params.capabilities;
    for (const group of [textDocument, workspace]) {
      for (const feature of Object.values(group ?? {})) {
        if (
          feature &&
          typeof feature === "object" &&
          "dynamicRegistration" in feature
        )
          feature.dynamicRegistration = false;
      }
    }
    params.capabilities.textDocument = {
      ...textDocument,
      synchronization: { ...textDocument?.synchronization, didSave: true },
      publishDiagnostics: { relatedInformation: true },
      references: { dynamicRegistration: false },
    };
    return params;
  }

  // CodeMirror compares URI strings. Pyright can reply with file:///d%3A/
  // for a document opened as file:///D:/. Keep versioned documents distinct.
  protected override processNotification(
    notification: Parameters<LanguageServerClient["processNotification"]>[0],
  ) {
    if (notification.method === "textDocument/publishDiagnostics") {
      const uri = notification.params?.uri;
      if (typeof uri === "string" && !/[?#]/.test(uri)) {
        const path = fileUriToPath(uri);
        if (path)
          return super.processNotification({
            ...notification,
            params: { ...notification.params, uri: pathToFileUri(path) },
          });
      }
    }
    super.processNotification(notification);
  }

  textDocumentReferences(params: {
    textDocument: { uri: string };
    position: LspPos;
    context: { includeDeclaration: boolean };
  }): Promise<LspLocation[] | null> {
    return this.raw.request(
      "textDocument/references",
      params,
      10_000,
    ) as Promise<LspLocation[] | null>;
  }

  private get sync() {
    const sync = this.capabilities?.textDocumentSync;
    if (typeof sync !== "number") return sync;
    return { openClose: sync !== 0, change: sync, save: sync !== 0 };
  }

  get synchronizationMethod() {
    return this.sync?.change === 1
      ? SynchronizationMethod.Full
      : SynchronizationMethod.Incremental;
  }

  override textDocumentDidOpen(
    params: Parameters<LanguageServerClient["textDocumentDidOpen"]>[0],
  ) {
    if (!this.sync?.openClose) return Promise.resolve();
    return super.textDocumentDidOpen(params);
  }

  override textDocumentDidChange(
    params: Parameters<LanguageServerClient["textDocumentDidChange"]>[0],
  ) {
    if (!this.sync?.change) return Promise.resolve();
    // CodeMirror numbers both didOpen and the first change zero.
    const { uri, version } = params.textDocument;
    return super.textDocumentDidChange({
      textDocument: { uri, version: version + 1 },
      contentChanges: params.contentChanges,
    });
  }

  textDocumentDidClose(uri: string): void {
    if (!this.sync?.openClose) return;
    void this.raw.notify("textDocument/didClose", { textDocument: { uri } });
  }

  textDocumentDidSave(uri: string, snapshot: string): void {
    const save = this.sync?.save;
    if (!save) return;
    void this.raw.notify("textDocument/didSave", {
      textDocument: { uri },
      text: typeof save === "object" && save.includeText ? snapshot : undefined,
    });
  }

  async shutdownGracefully(timeoutMs = 2000): Promise<void> {
    try {
      await this.raw.request("shutdown", null, timeoutMs);
      await this.raw.notify("exit", null);
    } catch {
      // Server already dead or unresponsive; the transport kill follows.
    }
  }

  private get raw(): RawRpc {
    return this as unknown as RawRpc;
  }
}
