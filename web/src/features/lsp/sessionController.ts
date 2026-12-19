import type { LspCustomServer } from "@/core/commands";
import { drivePathKey } from "@/core/desktopPaths";
import type { Extension } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import type { TeraxLspClient } from "@/features/lsp/lib/client";
import { type LspPreset, serverForLanguage } from "@/core/lspPresets";
import { pathToFileUri } from "@/features/lsp/lib/uri";
import type { Transport } from "codemirror-languageserver";

export type LspSpawnConfig = {
  command: string;
  args: string[];
  root: string;
  presetId?: string;
  sessionSlot?: number;
  env?: Record<string, string>;
  maxMemoryMb?: number;
};

export type LspExitInfo = {
  code: number | null;
  stderrTail: string;
  reason: string | null;
};

export interface LspTransport extends Transport {
  exitInfo: LspExitInfo | null;
  start(config: LspSpawnConfig): Promise<void>;
  stop(): Promise<void>;
}

type LspSessionStatus = "starting" | "running" | "error";
export type LspRuntimeSession = {
  key: string;
  presetId: string;
  root: string;
  status: LspSessionStatus;
};

type Platform = {
  isLocal(): boolean;
  preferences(): {
    lspActivation: Record<string, "enabled" | "dismissed">;
    lspCustomServers: LspCustomServer[];
  };
  detectBinary(command: string): Promise<string | null>;
  resolveRoot(path: string, markers: string[]): Promise<string | null>;
  hostPid(): Promise<number>;
  transport(): Promise<LspTransport>;
  reportError(title: string, options: { description: string }): void;
  runtime: {
    upsertSession(session: LspRuntimeSession): void;
    removeSession(key: string, presetId: string): void;
    removeSessionQuiet(key: string): void;
    bumpGeneration(presetId: string): void;
    setFailed(presetId: string, reason: string): void;
    clearFailed(presetId: string): void;
  };
};

export type LspDocHandle = {
  extension: Extension;
  saved: () => void;
  release: () => void;
};

const IDLE_SHUTDOWN_MS = 3 * 60 * 1000;
const CRASH_WINDOW_MS = 5 * 60 * 1000;
const MAX_CRASHES = 3;
const SHUTDOWN_TIMEOUT_MS = 2000;
const MAX_SESSIONS_PER_PRESET = 4;
const CRASH_COOLDOWN_MS = [2_000, 10_000, 30_000];
const EVICTION_MIN_AGE_MS = 10_000;

export function createLspSessionController(platform: Platform) {
  type Managed = {
    key: string;
    slot: number;
    preset: LspPreset;
    root: string;
    client: TeraxLspClient;
    transport: LspTransport;
    refs: Map<string, { tabId: number; count: number }>;
    idleTimer: ReturnType<typeof setTimeout> | null;
    closing: boolean;
    suppressRetry?: boolean;
    closePromise?: Promise<void>;
    bornAt: number;
  };

  const sessions = new Map<string, Managed>();
  type Starting = {
    presetId: string;
    slot: number;
    cancelled: boolean;
    promise: Promise<Managed | null>;
  };
  const creating = new Map<string, Starting>();
  const stopping = new Map<string, Promise<void>>();
  const crashTimes = new Map<string, number[]>();
  const retryTimers = new Map<string, ReturnType<typeof setTimeout>>();

  function basename(path: string): string {
    return path.split(/[\\/]/).pop() ?? path;
  }

  function crashedOut(key: string): boolean {
    const now = Date.now();
    const times = (crashTimes.get(key) ?? []).filter(
      (t) => now - t < CRASH_WINDOW_MS,
    );
    crashTimes.set(key, times);
    return times.length >= MAX_CRASHES;
  }

  function recordCrash(key: string): void {
    const times = crashTimes.get(key) ?? [];
    times.push(Date.now());
    crashTimes.set(key, times);
  }

  async function acquireDocExtension(
    { path, langId, tabId }: { path: string; langId: string; tabId: number },
    navigate?: (path: string, line: number, column: number) => void,
  ): Promise<LspDocHandle | null> {
    if (!platform.isLocal()) return null;
    const prefs = platform.preferences();
    const preset = serverForLanguage(
      langId,
      prefs.lspCustomServers,
      prefs.lspActivation,
    );
    if (!preset) return null;
    if (prefs.lspActivation[preset.id] !== "enabled") return null;
    if (!(await platform.detectBinary(preset.command))) return null;

    // No project root means no session: a per-directory fallback multiplied
    // servers per open file and burned gigabytes.
    const markers =
      preset.rootMarkers.length > 0 ? preset.rootMarkers : [".git"];
    const root = await platform.resolveRoot(path, markers).catch(() => null);
    if (!root) return null;
    const rootPath = drivePathKey(root) ?? root;
    const uri = pathToFileUri(drivePathKey(path) ?? path);
    const languageId = preset.languages[langId] ?? langId;
    const mod = await import("@/features/lsp/lib/client");
    const project = [...sessions.values()].filter(
      (s) => !s.closing && s.preset.id === preset.id && s.root === rootPath,
    );
    // Two tabs may hold different drafts of one URI. Keep each draft on
    // its server and try other running servers before starting one.
    const existing =
      project.find((s) => s.refs.get(uri)?.tabId === tabId) ??
      project.find((s) => !s.refs.has(uri));
    // The lib captures didOpen text when the editor plugin attaches and drops
    // didChange until the client is ready, so attaching early loses every
    // edit typed during startup and leaves the server's copy behind for good.
    const readySession = async (slot: number) => {
      const session = await acquireSession(preset, rootPath, slot);
      if (!session || session.closing) return null;
      await session.client.initializePromise;
      return session.closing || !session.client.ready ? null : session;
    };
    let managed = await readySession(existing?.slot ?? 0);
    for (let slot = 1; managed; slot++) {
      const owner = managed.refs.get(uri);
      if (!owner || owner.tabId === tabId) break;
      if (slot >= MAX_SESSIONS_PER_PRESET) return null;
      managed = await readySession(slot);
    }
    if (!managed) return null;
    const extension: Extension = [
      mod.lspInteractions({
        client: managed.client,
        documentUri: uri,
        rootPath,
        onExternal: navigate,
      }),
      mod.languageServerWithTransport({
        client: managed.client,
        transport: managed.transport,
        rootUri: pathToFileUri(managed.root),
        workspaceFolders: [
          { uri: pathToFileUri(managed.root), name: basename(managed.root) },
        ],
        documentUri: uri,
        languageId,
        allowHTMLContent: false,
        synchronizationMethod: mod.SynchronizationMethod.Incremental,
      }) as Extension,
    ];

    addRef(managed, uri, tabId);
    let released = false;
    return {
      extension,
      saved: () => {
        if (!released && !managed.closing)
          managed.client.textDocumentDidSave(uri);
      },
      release: () => {
        if (released) return;
        released = true;
        releaseRef(managed, uri);
      },
    };
  }

  async function acquireSession(
    preset: LspPreset,
    root: string,
    slot: number,
  ): Promise<Managed | null> {
    const key = `${preset.id}\u0000${root}\u0000${slot}`;
    if (
      !platform.isLocal() ||
      crashedOut(key) ||
      retryTimers.has(key) ||
      stopping.has(preset.id) ||
      platform.preferences().lspActivation[preset.id] !== "enabled"
    )
      return null;
    if (
      !sessions.has(key) &&
      !creating.has(key) &&
      new Set([
        ...[...sessions.values()]
          .filter((m) => m.preset.id === preset.id)
          .map((m) => m.key),
        ...[...creating.entries()]
          .filter(([, start]) => start.presetId === preset.id)
          .map(([key]) => key),
      ]).size >= MAX_SESSIONS_PER_PRESET
    ) {
      console.warn(
        `[lsp] session cap reached for ${preset.id}, skipping ${root}`,
      );
      return null;
    }

    // Evict idle sessions of other roots; the age guard keeps simultaneous
    // multi-root opens from evicting each other's newborn sessions.
    if (!sessions.has(key)) {
      const now = Date.now();
      for (const m of sessions.values()) {
        if (
          m.preset.id === preset.id &&
          m.refs.size === 0 &&
          !m.closing &&
          now - m.bornAt > EVICTION_MIN_AGE_MS
        ) {
          void closeSession(m).catch(reportStopFailure);
        }
      }
    }

    return sessions.get(key) ?? getOrCreateSession(key, preset, root, slot);
  }

  function getOrCreateSession(
    key: string,
    preset: LspPreset,
    root: string,
    slot: number,
  ): Promise<Managed | null> {
    let start = creating.get(key);
    if (!start) {
      start = {
        presetId: preset.id,
        slot,
        cancelled: false,
        promise: Promise.resolve(null),
      };
      creating.set(key, start);
      start.promise = createSession(key, preset, root, start).finally(() =>
        creating.delete(key),
      );
    }
    return start.promise;
  }

  async function createSession(
    key: string,
    preset: LspPreset,
    root: string,
    start: Starting,
  ): Promise<Managed | null> {
    const existing = sessions.get(key);
    if (existing) return existing;

    const store = platform.runtime;
    store.upsertSession({ key, presetId: preset.id, root, status: "starting" });

    const [transport, { TeraxLspClient }] = await Promise.all([
      platform.transport(),
      import("@/features/lsp/lib/client"),
    ]).catch((error) => {
      store.removeSessionQuiet(key);
      throw error;
    });

    if (TeraxLspClient.hostPid === null) {
      TeraxLspClient.hostPid = await platform.hostPid().catch(() => null);
    }

    if (start.cancelled) {
      store.removeSessionQuiet(key);
      return null;
    }
    try {
      await transport.start({
        command: preset.command,
        args: preset.args,
        root,
        presetId: preset.id,
        sessionSlot: start.slot,
        env: preset.env,
        maxMemoryMb: preset.maxMemoryMb,
      });
    } catch (e) {
      recordCrash(key);
      store.removeSession(key, preset.id);
      platform.reportError(`${preset.name} language server failed to start`, {
        description: String(e),
      });
      return null;
    }

    const rootUri = pathToFileUri(root);
    const client = new TeraxLspClient({
      transport,
      rootUri,
      workspaceFolders: [{ uri: rootUri, name: basename(root) }],
      documentUri: rootUri,
      languageId: "",
      initializationOptions: preset.initializationOptions,
      onClose: () => handleServerExit(key, transport),
      onError: (e) => console.error(`[lsp:${preset.id}]`, e),
    });

    const managed: Managed = {
      key,
      slot: start.slot,
      preset,
      root,
      client,
      transport,
      refs: new Map(),
      idleTimer: null,
      closing: false,
      bornAt: Date.now(),
    };
    sessions.set(key, managed);
    if (start.cancelled) {
      await closeSession(managed);
      return null;
    }
    // Exit can beat the map insert when the binary dies instantly (e.g. a
    // rustup proxy for an uninstalled component); reap it here.
    if (transport.exitInfo) {
      handleServerExit(key, transport);
      return null;
    }

    void client.initializePromise
      .then(() => {
        if (sessions.get(key) !== managed || managed.closing) return;
        const runtime = platform.runtime;
        if (!client.ready) {
          runtime.setFailed(preset.id, "The server did not initialize.");
          void closeSession(managed, true).catch(reportStopFailure);
          return;
        }
        runtime.clearFailed(preset.id);
        runtime.upsertSession({
          key,
          presetId: preset.id,
          root,
          status: "running",
        });
      })
      .catch((error) =>
        console.error(`[lsp:${preset.id}] initialization failed`, error),
      );

    return managed;
  }

  function handleServerExit(key: string, transport: LspTransport): void {
    const managed = sessions.get(key);
    if (!managed || managed.transport !== transport) return;
    if (managed.closing) {
      sessions.delete(key);
      managed.client.close();
      if (managed.suppressRetry) platform.runtime.removeSessionQuiet(key);
      else platform.runtime.removeSession(key, managed.preset.id);
      return;
    }
    managed.closing = true;
    if (managed.idleTimer) clearTimeout(managed.idleTimer);
    recordCrash(key);
    sessions.delete(key);
    managed.client.close();
    platform.runtime.removeSessionQuiet(key);
    const info = managed.transport.exitInfo;
    // Budget kills don't respawn: reloading would repay the startup peak
    // that got the server killed. Restart from the pill is explicit.
    if (info?.reason) {
      crashTimes.set(
        key,
        Array.from({ length: MAX_CRASHES }, () => Date.now()),
      );
      platform.runtime.setFailed(managed.preset.id, info.reason);
      platform.reportError(`${managed.preset.name} language server stopped`, {
        description: info.reason,
      });
      return;
    }
    const tail = info?.stderrTail;
    if (crashedOut(key)) {
      platform.runtime.setFailed(
        managed.preset.id,
        tail ? tail.slice(-300) : "The server kept crashing.",
      );
      platform.reportError(
        `${managed.preset.name} language server keeps crashing`,
        {
          description: tail
            ? tail.slice(-300)
            : "Giving up for this workspace.",
        },
      );
      return;
    }
    if (tail) {
      platform.reportError(`${managed.preset.name} language server exited`, {
        description: tail.slice(-300),
      });
    }
    // Delay the re-acquire trigger so an OOM-killed server doesn't respawn
    // into an instant second memory spike.
    const crashes = crashTimes.get(key)?.length ?? 1;
    const delay =
      CRASH_COOLDOWN_MS[Math.min(crashes - 1, CRASH_COOLDOWN_MS.length - 1)];
    clearTimeout(retryTimers.get(key));
    const timer = setTimeout(() => {
      retryTimers.delete(key);
      if (platform.isLocal())
        platform.runtime.bumpGeneration(managed.preset.id);
    }, delay);
    retryTimers.set(key, timer);
  }

  function addRef(managed: Managed, uri: string, tabId: number): void {
    if (managed.idleTimer) {
      clearTimeout(managed.idleTimer);
      managed.idleTimer = null;
    }
    const ref = managed.refs.get(uri);
    if (ref) ref.count++;
    else managed.refs.set(uri, { tabId, count: 1 });
  }

  function releaseRef(managed: Managed, uri: string): void {
    const ref = managed.refs.get(uri);
    if (!ref) return;
    ref.count--;
    if (ref.count > 0) return;
    managed.refs.delete(uri);
    if (!managed.closing) managed.client.textDocumentDidClose(uri);
    if (managed.refs.size === 0 && !managed.closing) {
      managed.idleTimer = setTimeout(() => {
        void closeSession(managed).catch(reportStopFailure);
      }, IDLE_SHUTDOWN_MS);
    }
  }

  function reportStopFailure(error: unknown): void {
    console.error("[lsp] shutdown failed", error);
    platform.reportError("Language server failed to stop", {
      description: String(error),
    });
  }

  function closeSession(managed: Managed, withoutRetry = false): Promise<void> {
    if (managed.closePromise) return managed.closePromise;
    managed.closing = true;
    managed.suppressRetry = withoutRetry;
    if (managed.idleTimer) {
      clearTimeout(managed.idleTimer);
      managed.idleTimer = null;
    }
    managed.closePromise = (async () => {
      await managed.client.shutdownGracefully(SHUTDOWN_TIMEOUT_MS);
      await managed.transport.stop();
      if (sessions.get(managed.key) === managed) {
        sessions.delete(managed.key);
        if (withoutRetry) platform.runtime.removeSessionQuiet(managed.key);
        else platform.runtime.removeSession(managed.key, managed.preset.id);
      }
    })().catch((error) => {
      managed.closePromise = undefined;
      throw error;
    });
    return managed.closePromise;
  }

  function stopPresetSessions(presetId: string): Promise<void> {
    const existing = stopping.get(presetId);
    if (existing) return existing;
    const starts = [...creating.values()].filter(
      (s) => s.presetId === presetId,
    );
    for (const start of starts) start.cancelled = true;
    const stopped = Promise.resolve()
      .then(async () => {
        const targets = [...sessions.values()].filter(
          (m) => m.preset.id === presetId,
        );
        await Promise.all([
          ...targets.map((m) => closeSession(m)),
          ...starts.map((s) => s.promise),
        ]);
        for (const key of crashTimes.keys()) {
          if (!key.startsWith(`${presetId}\u0000`)) continue;
          crashTimes.delete(key);
          clearTimeout(retryTimers.get(key));
          retryTimers.delete(key);
        }
      })
      .finally(() => stopping.delete(presetId));
    stopping.set(presetId, stopped);
    return stopped;
  }

  async function lspFormatDocument(
    view: EditorView,
  ): Promise<"done" | "unsupported"> {
    if (sessions.size === 0) return "unsupported";
    const { formatDocumentAndWait } = await import("@/features/lsp/lib/client");
    return formatDocumentAndWait(view);
  }

  // Open docs re-acquire automatically via the generation bump, so a stop
  // while still enabled is a restart.
  async function restartPresetSessions(presetId: string): Promise<void> {
    await stopPresetSessions(presetId);
    const store = platform.runtime;
    store.clearFailed(presetId);
    store.bumpGeneration(presetId);
  }

  async function dispose(): Promise<void> {
    for (const timer of retryTimers.values()) clearTimeout(timer);
    retryTimers.clear();
    const presets = new Set([
      ...[...sessions.values()].map((managed) => managed.preset.id),
      ...[...creating.values()].map((starting) => starting.presetId),
    ]);
    await Promise.allSettled([...presets].map(stopPresetSessions));
  }

  return {
    dispose,
    acquireDocExtension,
    lspFormatDocument,
    restartPresetSessions,
    stopPresetSessions,
    reportStopFailure,
  };
}
