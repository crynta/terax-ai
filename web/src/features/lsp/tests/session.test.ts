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

function fakeServer() {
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
        result: { uri: "file:///project/definition.ts", range },
      });
    if (message.method === "textDocument/references")
      publish({
        id: message.id,
        result: [
          { uri, range },
          { uri: "file:///project/definition.ts", range },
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

function controller(server: ReturnType<typeof fakeServer>) {
  return createLspSessionController({
    isLocal: () => true,
    preferences: () => ({
      lspActivation: { typescript: "enabled" },
      lspCustomServers: [],
    }),
    detectBinary: async () => "/bin/fake",
    resolveRoot: async () => "/project",
    hostPid: async () => 123,
    transport: async () => server.transport,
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
      expect(navigate).toHaveBeenCalledWith("/project/definition.ts", 1),
    );
    expect(
      runScopeHandlers(
        view,
        new KeyboardEvent("keydown", { key: "F12", shiftKey: true }),
        "editor",
      ),
    ).toBe(true);
    await vi.waitFor(() =>
      expect(
        view?.dom.querySelector(".cm-lsp-locations")?.textContent,
      ).toContain("definition.ts:1"),
    );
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
