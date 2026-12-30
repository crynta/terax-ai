import { lintGutter } from "@codemirror/lint";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import type { Channel } from "@tauri-apps/api/core";
import type { LanguageServerClient } from "codemirror-languageserver";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ChannelLspTransport } from "../channelTransport";
import {
  createLspSessionController,
  type LspDocHandle,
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
function doc(path: string, tabId = 1) {
  return { path, tabId, langId: "ts" };
}

const range = {
  start: { line: 0, character: 0 },
  end: { line: 0, character: 3 },
};

function fakeServer(
  definition = { uri: "file:///project/definition.ts", range },
  options: {
    deferInitialize?: boolean;
    sync?: LanguageServerClient["capabilities"]["textDocumentSync"];
  } = {},
) {
  let receive: Channel<ArrayBuffer>;
  let finishInitialize: (() => void) | undefined;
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
      const respond = () =>
        publish({
          id: message.id,
          result: {
            capabilities: {
              documentFormattingProvider: true,
              definitionProvider: true,
              referencesProvider: true,
              textDocumentSync: options.sync ?? 2,
            },
          },
        });
      if (options.deferInitialize) finishInitialize = respond;
      else respond();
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
    finishInitialize: () => finishInitialize?.(),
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

async function syncDocument(
  sync: LanguageServerClient["capabilities"]["textDocumentSync"],
) {
  const server = fakeServer(undefined, { sync });
  const service = controller(server);
  const handle = await service.acquireDocExtension(doc(file));
  if (!handle) throw new Error("expected a session");
  view = new EditorView({ doc: "a\nβ", extensions: handle.extension });
  await Promise.resolve();
  view.dispatch({ changes: { from: 3, insert: "!" } });
  view.dispatch({ changes: { from: 0, to: 1, insert: "A" } });
  handle.saved("a\nβ!");
  handle.release();
  await service.restartPresetSessions("typescript");
  return (name: string) =>
    server.messages
      .filter((m) => m.method === `textDocument/${name}`)
      .map((m) => m.params);
}

describe("editor language server", () => {
  it.each([1, { openClose: true, change: 1, save: true }] as const)(
    "sends the whole document for sync %j",
    async (sync) => {
      const sent = await syncDocument(sync);
      expect(sent("didOpen")).toMatchObject([
        { textDocument: { uri, version: 0 } },
      ]);
      expect(sent("didChange")).toEqual([
        {
          textDocument: { uri, version: 1 },
          contentChanges: [{ text: "a\nβ!" }],
        },
        {
          textDocument: { uri, version: 2 },
          contentChanges: [{ text: "A\nβ!" }],
        },
      ]);
      expect(sent("didSave")).toEqual([{ textDocument: { uri } }]);
      expect(sent("didClose")).toEqual([{ textDocument: { uri } }]);
    },
  );

  it("includes the saved snapshot even if the buffer changed again", async () => {
    const sent = await syncDocument({
      openClose: true,
      change: 2,
      save: { includeText: true },
    });
    expect(sent("didChange")[0]).toMatchObject({
      textDocument: { uri, version: 1 },
      contentChanges: [{ text: "!", range: expect.anything() }],
    });
    expect(sent("didSave")).toEqual([{ textDocument: { uri }, text: "a\nβ!" }]);
  });

  it.each([0, { openClose: false, change: 0, save: false }] as const)(
    "skips disabled document notifications for sync %j",
    async (sync) => {
      const sent = await syncDocument(sync);
      for (const name of ["didOpen", "didChange", "didSave", "didClose"])
        expect(sent(name)).toEqual([]);
    },
  );

  it("keeps open and close independent of edits and saves", async () => {
    const sent = await syncDocument({ openClose: true });
    expect(sent("didOpen")).toHaveLength(1);
    expect(sent("didClose")).toHaveLength(1);
    expect(sent("didChange")).toEqual([]);
    expect(sent("didSave")).toEqual([]);
  });

  it("shares a server and completes the editor request and document sync flows", async () => {
    const server = fakeServer();
    const navigate = vi.fn();
    Object.defineProperty(Element.prototype, "scrollIntoView", {
      configurable: true,
      value: vi.fn(),
    });
    const service = controller(server);
    const [opened, second] = await Promise.all([
      service.acquireDocExtension(doc(file), navigate),
      service.acquireDocExtension(doc("/project/second.ts", 2)),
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
    expect(
      server.messages.find(({ method }) => method === "initialize")?.params,
    ).toMatchObject({
      capabilities: {
        textDocument: {
          synchronization: { dynamicRegistration: false, didSave: true },
          formatting: { dynamicRegistration: false },
          rangeFormatting: { dynamicRegistration: false },
          completion: {
            dynamicRegistration: false,
            completionItem: { snippetSupport: false },
          },
        },
      },
    });
    expect(server.spawn).toHaveBeenCalledTimes(1);
    expect(server.spawn.mock.calls[0][0]).toMatchObject({
      presetId: "typescript",
      root: "/project",
      sessionSlot: 0,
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
    opened.saved(view.state.doc.toString());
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

  it("keeps a pending document alive while another project opens", async () => {
    const server = fakeServer(undefined, { deferInitialize: true });
    const other = fakeServer();
    const service = controller(
      server,
      async (path) => (path === file ? "/project" : "/other"),
      vi
        .fn()
        .mockResolvedValueOnce(server.transport)
        .mockResolvedValueOnce(other.transport),
    );
    let settled = false;
    const opening = service.acquireDocExtension(doc(file)).then((opened) => {
      settled = true;
      return opened;
    });
    await vi.waitFor(() =>
      expect(
        server.messages.some(({ method }) => method === "initialize"),
      ).toBe(true),
    );
    const now = Date.now;
    const clock = vi
      .spyOn(Date, "now")
      .mockImplementation(() => now() + 11_000);
    try {
      const second = await service.acquireDocExtension(
        doc("/other/file.ts", 2),
      );
      expect(second).not.toBeNull();
      expect(settled).toBe(false);
      expect(server.kill).not.toHaveBeenCalled();
      server.finishInitialize();
      const handle = await opening;
      expect(handle).not.toBeNull();
      handle?.release();
      second?.release();
    } finally {
      clock.mockRestore();
      await service.dispose();
    }
  });

  it.each([
    ["d:/project/draft.ts", false],
    ["D:/project/draft.ts", false],
    ["d:/project/draft.ts", true],
    ["D:/project/draft.ts", true],
    ["D:\\project\\draft.ts", true],
  ] as const)(
    "isolates a second draft restored as %s (shared root %s)",
    async (alias, sharedRoot) => {
      const servers = [fakeServer(), fakeServer()];
      let count = 0;
      const service = controller(
        servers[0],
        async (path) =>
          sharedRoot
            ? "D:\\project"
            : path.slice(
                0,
                Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")),
              ),
        async () => servers[count++].transport,
      );
      const paths = ["D:\\project\\draft.ts", alias];
      const docs = ["const first = 1", "const second = 2"];
      const handles: LspDocHandle[] = [];
      const views: EditorView[] = [];
      try {
        const opened = await Promise.all(
          paths.map((path, i) => service.acquireDocExtension(doc(path, i + 1))),
        );
        for (const [i, handle] of opened.entries()) {
          if (!handle) throw new Error("expected session handle");
          handles.push(handle);
          views.push(
            new EditorView({ doc: docs[i], extensions: handle.extension }),
          );
        }
        expect(count).toBe(2);
        for (const [i, server] of servers.entries()) {
          expect(server.spawn.mock.calls[0][0]).toMatchObject({
            root: "D:/project",
            presetId: "typescript",
            sessionSlot: i,
          });
          await vi.waitFor(() =>
            expect(
              server.messages.filter(
                ({ method }) => method === "textDocument/didOpen",
              ),
            ).toMatchObject([{ params: { textDocument: { text: docs[i] } } }]),
          );
          const value = ` // draft ${i}`;
          views[i].dispatch({
            changes: { from: docs[i].length, insert: value },
          });
          await vi.waitFor(() =>
            expect(
              server.messages.filter(
                ({ method }) => method === "textDocument/didChange",
              ),
            ).toMatchObject([
              { params: { contentChanges: [{ text: value }] } },
            ]),
          );
        }
        handles[0].saved(views[0].state.doc.toString());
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
        views[0].destroy();
        views.shift();
        handles[0].release();
        await vi.waitFor(() =>
          expect(
            servers[0].messages.filter(
              ({ method }) => method === "textDocument/didClose",
            ),
          ).toHaveLength(1),
        );
        expect(
          servers[1].messages.some(
            ({ method }) => method === "textDocument/didClose",
          ),
        ).toBe(false);
      } finally {
        for (const editor of views) editor.destroy();
        for (const handle of handles) handle.release();
        await service.restartPresetSessions("typescript");
      }
    },
  );

  it("shares the project across drive spellings for different documents", async () => {
    const server = fakeServer();
    const service = controller(server, async (path) =>
      path.startsWith("D:") ? "D:\\project" : "d:/project",
    );
    try {
      const handles = await Promise.all([
        service.acquireDocExtension(doc("D:\\project\\a.ts", 1)),
        service.acquireDocExtension(doc("d:/project/b.ts", 2)),
      ]);
      expect(handles.every(Boolean)).toBe(true);
      expect(server.spawn).toHaveBeenCalledTimes(1);
      for (const handle of handles) handle?.release();
    } finally {
      await service.dispose();
    }
  });

  it("keeps a tab on its own server when another draft closes and bounds concurrent opens", async () => {
    const servers = Array.from({ length: 4 }, () => fakeServer());
    let spawns = 0;
    const service = controller(
      servers[0],
      undefined,
      async () => servers[spawns++].transport,
    );
    const open = (id: number) => service.acquireDocExtension(doc(file, id));
    try {
      const handles = await Promise.all([1, 2, 3, 4, 5].map(open));
      expect(handles.map(Boolean)).toEqual([true, true, true, true, false]);
      expect(
        servers.map(({ spawn }) => spawn.mock.calls[0][0].sessionSlot),
      ).toEqual([0, 1, 2, 3]);
      handles[0]?.release();
      const second = await open(2);
      second?.saved("second");
      await vi.waitFor(() =>
        expect(
          servers.map(({ messages }) =>
            messages.some(({ method }) => method === "textDocument/didSave"),
          ),
        ).toEqual([false, true, false, false]),
      );
      const next = await open(5);
      expect(next).not.toBeNull();
      expect(spawns).toBe(4);
      next?.release();
      second?.release();
      for (const handle of handles) handle?.release();
    } finally {
      await service.dispose();
    }
  });

  it("shares the surviving server after a memory limit stops the first draft", async () => {
    const first = fakeServer();
    const second = fakeServer();
    const transport = vi
      .fn()
      .mockResolvedValueOnce(first.transport)
      .mockResolvedValueOnce(second.transport);
    const service = controller(first, undefined, transport);
    try {
      const original = await service.acquireDocExtension(doc(file, 1));
      const draft = await service.acquireDocExtension(doc(file, 2));
      first.spawn.mock.calls[0][2].onmessage({
        code: null,
        reason: "Memory limit",
        stderrTail: "",
      });

      const other = await service.acquireDocExtension(
        doc("/project/util.ts", 3),
      );
      expect(other).not.toBeNull();
      other?.saved("util");
      await vi.waitFor(() =>
        expect(second.messages).toContainEqual(
          expect.objectContaining({
            method: "textDocument/didSave",
            params: {
              textDocument: { uri: "file:///project/util.ts" },
            },
          }),
        ),
      );
      expect(await service.acquireDocExtension(doc(file, 1))).toBeNull();
      expect(transport).toHaveBeenCalledTimes(2);
      other?.release();
      draft?.release();
      original?.release();
    } finally {
      await service.dispose();
    }
  });

  it("closes a document once after its tab releases the last handle", async () => {
    const server = fakeServer();
    const service = controller(server);
    const handles = await Promise.all(
      ["D:/a.ts", "d:/a.ts", "D:\\a.ts"].map((path) =>
        service.acquireDocExtension(doc(path)),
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
      handles[0]?.saved("first");
      handles[1]?.saved("second");
      handles[1]?.release();
      await vi.waitFor(() =>
        expect(
          server.messages.filter(
            ({ method }) => method === "textDocument/didSave",
          ),
        ).toHaveLength(1),
      );
      expect(server.spawn).toHaveBeenCalledTimes(1);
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
        doc("D:\\project\\current.ts"),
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

  it.each([
    { path: file, source: uri, others: ["file:///project/another.ts"] },
    {
      path: "D:\\équipe + #\\Main.ts",
      source: "file:///d%3A/%C3%A9quipe%20%2B%20%23/Main.ts",
      others: [
        "file:///d%3A/%C3%A9quipe%20%2B%20%23/main.ts",
        "file://build-host/d%3A/%C3%A9quipe%20%2B%20%23/Main.ts",
        "file:///d%3A/%C3%A9quipe%20%2B%20%23/Main.ts?rev=2",
        "file:///d%3A/%C3%A9quipe%20%2B%20%23/Main.ts#cell",
      ],
    },
  ])(
    "renders and clears diagnostics only for $path",
    async ({ path, source, others }) => {
      const server = fakeServer();
      const service = controller(server);
      const opened = await service.acquireDocExtension(doc(path));
      if (!opened) throw new Error("expected session handle");

      view = new EditorView({
        parent: document.body,
        doc: "var foo",
        extensions: [lintGutter(), opened.extension],
      });
      await vi.waitFor(() =>
        expect(
          server.messages.some(
            ({ method }) => method === "textDocument/didOpen",
          ),
        ).toBe(true),
      );

      const diagnostics = [{ range, severity: 1, message: "Use let" }];
      for (const other of others) {
        server.publish({
          method: "textDocument/publishDiagnostics",
          params: { uri: other, diagnostics },
        });
        expect(view.dom.querySelector(".cm-lintRange-error")).toBeNull();
      }
      server.publish({
        method: "textDocument/publishDiagnostics",
        params: { uri: source, diagnostics },
      });
      expect(view.dom.querySelector(".cm-lintRange-error")?.textContent).toBe(
        "var",
      );
      await vi.waitFor(() =>
        expect(view?.dom.querySelector(".cm-lint-marker-error")).not.toBeNull(),
      );

      server.publish({
        method: "textDocument/publishDiagnostics",
        params: { uri: source, diagnostics: [] },
      });
      expect(view.dom.querySelector(".cm-lintRange-error")).toBeNull();
      view.destroy();
      view = undefined;
      opened.release();
      await service.restartPresetSessions("typescript");
    },
  );
});
