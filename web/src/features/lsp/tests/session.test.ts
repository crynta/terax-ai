import { lintGutter } from "@codemirror/lint";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import type { Channel } from "@tauri-apps/api/core";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ChannelLspTransport } from "../channelTransport";
import {
  createLspSessionController,
  type LspExitInfo,
} from "../sessionController";

vi.mock("@tauri-apps/api/core", () => ({
  Channel: class {},
}));

type Packet = {
  id?: number | string;
  method?: string;
  params?: unknown;
  result?: unknown;
};

const file = "/project/main.ts";
const uri = "file:///project/main.ts";
const range = {
  start: { line: 0, character: 0 },
  end: { line: 0, character: 3 },
};

function fakeServer(
  definition = { uri: "file:///project/definition.ts", range },
) {
  let receive: Channel<ArrayBuffer>;
  const messages: Packet[] = [];
  const publish = (message: Packet) => {
    const frame = new TextEncoder().encode(
      JSON.stringify({ jsonrpc: "2.0", ...message }),
    );
    receive.onmessage(frame.buffer);
  };
  const spawn = vi.fn(
    async (
      _config,
      onMessage: Channel<ArrayBuffer>,
      _onExit: Channel<LspExitInfo>,
    ) => {
      receive = onMessage;
      publish({
        id: 0,
        method: "workspace/configuration",
        params: { items: [{ section: "typescript" }, { section: "editor" }] },
      });
      return 42;
    },
  );
  const send = vi.fn(async (_id: number, text: string) => {
    const message: Packet = JSON.parse(text);
    messages.push(message);
    if (message.method === "initialize") {
      publish({
        id: message.id,
        result: {
          capabilities: {
            documentFormattingProvider: true,
            definitionProvider: true,
            referencesProvider: true,
            textDocumentSync: 2,
          },
        },
      });
    }
    if (message.method === "textDocument/formatting")
      publish({ id: message.id, result: [{ range, newText: "let" }] });
    if (message.method === "textDocument/definition")
      publish({
        id: message.id,
        result: definition,
      });
    if (message.method === "textDocument/references")
      publish({
        id: message.id,
        result: [
          { uri, range },
          ...[12, 6, 12].map((character) => ({
            uri: "file:///project/definition.ts",
            range: { start: { line: 16, character } },
          })),
        ],
      });
    if (message.method === "shutdown")
      publish({ id: message.id, result: null });
  });
  const kill = vi.fn(async () => {});
  return {
    transport: new ChannelLspTransport({ spawn, send, kill }),
    spawn,
    kill,
    publish,
    messages,
  };
}

function controller(
  server: ReturnType<typeof fakeServer>,
  resolveRoot: (path: string) => Promise<string> = async () => "/project",
  transport = async () => server.transport,
) {
  return createLspSessionController({
    isLocal: () => true,
    preferences: () => ({
      lspActivation: { typescript: "enabled" },
      lspCustomServers: [],
    }),
    detectBinary: async () => "/bin/fake",
    resolveRoot,
    hostPid: async () => 123,
    transport,
    reportError: vi.fn(),
    runtime: {
      upsertSession: vi.fn(),
      removeSession: vi.fn(),
      removeSessionQuiet: vi.fn(),
      bumpGeneration: vi.fn(),
      setFailed: vi.fn(),
      clearFailed: vi.fn(),
    },
  });
}

let view: EditorView | undefined;
afterEach(() => {
  view?.destroy();
  view = undefined;
  document.body.replaceChildren();
  Reflect.deleteProperty(Element.prototype, "scrollIntoView");
});

describe("editor language server", () => {
  it("shares a server and completes the editor request and document sync flows", async () => {
    const server = fakeServer();
    const navigate = vi.fn();
    Object.defineProperty(Element.prototype, "scrollIntoView", {
      configurable: true,
      value: vi.fn(),
    });
    const service = controller(server);
    const [opened, second] = await Promise.all([
      service.acquireDocExtension(file, "ts", navigate),
      service.acquireDocExtension("/project/second.ts", "ts"),
    ]);
    if (!opened || !second) throw new Error("expected session handles");

    view = new EditorView({
      parent: document.body,
      doc: "var foo",
      extensions: opened.extension,
    });
    await vi.waitFor(() =>
      expect(
        server.messages.some(({ method }) => method === "textDocument/didOpen"),
      ).toBe(true),
    );
    expect(server.spawn).toHaveBeenCalledTimes(1);
    expect(server.spawn.mock.calls[0][0]).toMatchObject({
      presetId: "typescript",
      root: "/project",
    });
    expect(
      server.messages.filter((message) => message.id === 0 && !message.method),
    ).toEqual([{ jsonrpc: "2.0", id: 0, result: [null, null] }]);
    expect(server.messages).toContainEqual(
      expect.objectContaining({
        method: "textDocument/didOpen",
        params: {
          textDocument: {
            uri,
            languageId: "typescript",
            text: "var foo",
            version: expect.any(Number),
          },
        },
      }),
    );

    view.dispatch({ changes: { from: 7, insert: " = 1" } });
    await expect(service.lspFormatDocument(view)).resolves.toBe("done");
    expect(view.state.doc.toString()).toBe("let foo = 1");
    expect(
      runScopeHandlers(
        view,
        new KeyboardEvent("keydown", { key: "F12" }),
        "editor",
      ),
    ).toBe(true);
    await vi.waitFor(() =>
      expect(navigate).toHaveBeenCalledWith("/project/definition.ts", 1, 1),
    );
    expect(
      runScopeHandlers(
        view,
        new KeyboardEvent("keydown", { key: "F12", shiftKey: true }),
        "editor",
      ),
    ).toBe(true);
    await vi.waitFor(() =>
      expect(view?.dom.querySelector(".cm-lsp-locations")).toBeTruthy(),
    );
    const references = view.dom.querySelectorAll(".cm-lsp-locations li");
    expect(Array.from(references, (row) => row.textContent)).toEqual([
      "definition.ts:17:7",
      "definition.ts:17:13",
      "main.ts:1:1",
    ]);
    expect(references[1].getAttribute("title")).toBe(
      "/project/definition.ts:17:13",
    );
    references[1].dispatchEvent(new MouseEvent("mousedown"));
    expect(navigate).toHaveBeenLastCalledWith("/project/definition.ts", 17, 13);
    service.notifyDocumentSaved(file);
    view.destroy();
    view = undefined;
    opened.release();
    second.release();
    await service.restartPresetSessions("typescript");

    const changes = server.messages.filter(
      ({ method }) => method === "textDocument/didChange",
    );
    expect(changes[0].params).toMatchObject({
      textDocument: { uri },
      contentChanges: [
        {
          text: " = 1",
          range: {
            start: { line: 0, character: 7 },
            end: { line: 0, character: 7 },
          },
        },
      ],
    });
    expect(server.messages.map(({ method }) => method)).toEqual(
      expect.arrayContaining([
        "initialize",
        "initialized",
        "textDocument/formatting",
        "textDocument/didSave",
        "textDocument/didClose",
        "shutdown",
        "exit",
      ]),
    );
    expect(server.kill).toHaveBeenCalledWith(42);
  });

  it.each(["d:/project/draft.ts", "D:/project/draft.ts"])(
    "isolates a second draft restored as %s",
    async (alias) => {
      const servers = [fakeServer(), fakeServer()];
      let count = 0;
      const service = controller(
        servers[0],
        async (path) =>
          path.slice(
            0,
            Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")),
          ),
        async () => servers[count++].transport,
      );
      const paths = ["D:\\project\\draft.ts", alias];
      const docs = ["const first = 1", "const second = 2"];
      const handles = [];
      const views = [];
      try {
        for (const [i, path] of paths.entries()) {
          const handle = await service.acquireDocExtension(path, "ts");
          if (!handle) throw new Error("expected session handle");
          handles.push(handle);
          views.push(
            new EditorView({ doc: docs[i], extensions: handle.extension }),
          );
        }
        expect(count).toBe(2);
        for (const [i, server] of servers.entries()) {
          await vi.waitFor(() =>
            expect(
              server.messages.filter(
                ({ method }) => method === "textDocument/didOpen",
              ),
            ).toMatchObject([{ params: { textDocument: { text: docs[i] } } }]),
          );
        }
        service.notifyDocumentSaved(paths[0]);
        await vi.waitFor(() =>
          expect(
            servers[0].messages.some(
              ({ method }) => method === "textDocument/didSave",
            ),
          ).toBe(true),
        );
        expect(
          servers[1].messages.some(
            ({ method }) => method === "textDocument/didSave",
          ),
        ).toBe(false);
      } finally {
        for (const editor of views) editor.destroy();
        for (const handle of handles) handle.release();
        await service.restartPresetSessions("typescript");
      }
    },
  );

  it("closes a document once after the last handle using its URI is released", async () => {
    const server = fakeServer();
    const service = controller(server);
    const handles = await Promise.all(
      ["D:/a.ts", "D:/a.ts", "D:\\a.ts"].map((path) =>
        service.acquireDocExtension(path, "ts"),
      ),
    );
    try {
      expect(handles.every(Boolean)).toBe(true);
      const closes = () =>
        server.messages.filter(
          ({ method }) => method === "textDocument/didClose",
        );
      handles[0]?.release();
      handles[0]?.release();
      handles[1]?.release();
      await Promise.resolve();
      expect(closes()).toHaveLength(0);
      handles[2]?.release();
      await vi.waitFor(() => expect(closes()).toHaveLength(1));
    } finally {
      for (const handle of handles) handle?.release();
      await service.restartPresetSessions("typescript");
    }
  });

  it.each(["references", "edit", "blur", "destroy"])(
    "ignores a pending definition after %s",
    async (action) => {
      const { lspInteractions } = await import("../lib/client");
      const stale = { uri: "file:///project/stale.ts", range };
      let finish!: (value: typeof stale) => void;
      const pending = new Promise<typeof stale>((resolve) => {
        finish = resolve;
      });
      const navigate = vi.fn();
      view = new EditorView({
        parent: document.body,
        doc: "foo",
        extensions: lspInteractions({
          client: {
            textDocumentDefinition: () => pending,
            textDocumentReferences: async () => [
              { uri: "file:///project/new.ts", range },
            ],
          },
          documentUri: uri,
          rootPath: "/project",
          onExternal: navigate,
        }),
      });
      const key = (shiftKey: boolean) =>
        new KeyboardEvent("keydown", { key: "F12", shiftKey });
      runScopeHandlers(view, key(false), "editor");
      if (action === "references") runScopeHandlers(view, key(true), "editor");
      if (action === "edit")
        view.dispatch({ changes: { from: 0, insert: "x" } });
      if (action === "blur")
        view.contentDOM.dispatchEvent(new FocusEvent("blur"));
      if (action === "destroy") {
        view.destroy();
        view = undefined;
      }
      finish(stale);
      await pending;
      if (action === "references") {
        expect(navigate).toHaveBeenCalledExactlyOnceWith(
          "/project/new.ts",
          1,
          1,
        );
      } else {
        expect(navigate).not.toHaveBeenCalled();
      }
    },
  );

  it.each([
    ["current", "file:///d%3A/project/current.ts"],
    ["current", "file://localhost/d%3A/project/current.ts"],
    ["other", "file:///d%3A/project/other.ts"],
  ])(
    "navigates to the %s document for the Windows definition URI %s",
    async (name, uri) => {
      const server = fakeServer({
        uri,
        range: {
          start: { line: 1, character: 6 },
          end: { line: 1, character: 9 },
        },
      });
      const navigate = vi.fn();
      const service = controller(server);
      const opened = await service.acquireDocExtension(
        "D:\\project\\current.ts",
        "ts",
        navigate,
      );
      if (!opened) throw new Error("expected session handle");
      view = new EditorView({
        parent: document.body,
        doc: "// top\nconst foo = 1",
        extensions: opened.extension,
      });
      try {
        await vi.waitFor(() =>
          expect(
            server.messages.some(
              ({ method }) => method === "textDocument/didOpen",
            ),
          ).toBe(true),
        );
        runScopeHandlers(
          view,
          new KeyboardEvent("keydown", { key: "F12" }),
          "editor",
        );
        if (name === "current") {
          const target = view.state.doc.line(2).from + 6;
          await vi.waitFor(() =>
            expect(view?.state.selection.main.head).toBe(target),
          );
          expect(navigate).not.toHaveBeenCalled();
        } else {
          await vi.waitFor(() =>
            expect(navigate).toHaveBeenCalledExactlyOnceWith(
              "D:/project/other.ts",
              2,
              7,
            ),
          );
        }
      } finally {
        view.destroy();
        view = undefined;
        opened.release();
        await service.restartPresetSessions("typescript");
      }
    },
  );

  it("renders and clears a diagnostic mark for the matching document only", async () => {
    const server = fakeServer();
    const service = controller(server);
    const opened = await service.acquireDocExtension(file, "ts");
    if (!opened) throw new Error("expected session handle");

    view = new EditorView({
      parent: document.body,
      doc: "var foo",
      extensions: [lintGutter(), opened.extension],
    });
    await vi.waitFor(() =>
      expect(
        server.messages.some(({ method }) => method === "textDocument/didOpen"),
      ).toBe(true),
    );

    const diagnostics = [{ range, severity: 1, message: "Use let" }];
    server.publish({
      method: "textDocument/publishDiagnostics",
      params: { uri: "file:///project/another.ts", diagnostics },
    });
    expect(view.dom.querySelector(".cm-lintRange-error")).toBeNull();
    server.publish({
      method: "textDocument/publishDiagnostics",
      params: { uri, diagnostics },
    });
    expect(view.dom.querySelector(".cm-lintRange-error")?.textContent).toBe(
      "var",
    );
    await vi.waitFor(() =>
      expect(view?.dom.querySelector(".cm-lint-marker-error")).not.toBeNull(),
    );

    server.publish({
      method: "textDocument/publishDiagnostics",
      params: { uri, diagnostics: [] },
    });
    expect(view.dom.querySelector(".cm-lintRange-error")).toBeNull();
    view.destroy();
    view = undefined;
    opened.release();
    await service.restartPresetSessions("typescript");
  });
});
