import { commands as editorCommands } from "@/core/editorBindings";
import {
  commands,
  type Settings_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { toast } from "@/ui/toast";
import type { EditorView } from "@codemirror/view";
import { serverForLanguage } from "@/core/lspPresets";
import {
  createContext,
  createEffect,
  createMemo,
  createSignal,
  createStore,
  type Element,
  onCleanup,
  useContext,
} from "solid-js";
import type { LspDocHandle, LspRuntimeSession } from "./sessionController";

type Preferences = Pick<
  Settings_Serialize,
  "lspActivation" | "lspCustomServers" | "terminalShell"
>;
const emptyPreferences: Preferences = {
  lspActivation: {},
  lspCustomServers: [],
  terminalShell: "",
};

function createLspRuntime(
  preferences: () => Preferences,
  native: () => boolean,
  isLocal: () => boolean,
) {
  const [status, setStatus] = createStore({
    sessions: {} as Record<string, LspRuntimeSession>,
    generations: {} as Record<string, number>,
    failures: {} as Record<string, string>,
    detected: {} as Record<string, string | null>,
  });
  const pending = new Map<string, Promise<string | null>>();
  const detectedEpoch = new Map<string, number>();
  const probed = new Set<string>();
  let probeEpoch = 0;
  let controller:
    | Promise<
        ReturnType<
          typeof import("./sessionController").createLspSessionController
        >
      >
    | undefined;
  let disposed = false;

  const detect = (command: string, force = false) => {
    const current = pending.get(command);
    if (current) return force ? current : current.catch(() => null);
    if (
      !force &&
      Object.hasOwn(status.detected, command) &&
      detectedEpoch.get(command) === probeEpoch
    )
      return Promise.resolve(status.detected[command]);
    const epoch = probeEpoch;
    probed.add(command);
    const handle = editorCommands
      .lspProbe(command, force)
      .catch((error: unknown) => {
        if (force && epoch === probeEpoch) throw error;
        return null;
      })
      .then((path) => {
        if (epoch !== probeEpoch) return null;
        detectedEpoch.set(command, epoch);
        setStatus((draft) => {
          draft.detected[command] = path;
        });
        return path;
      })
      .finally(() => {
        if (pending.get(command) === handle) pending.delete(command);
      });
    pending.set(command, handle);
    return handle;
  };

  const bumpGeneration = (presetId: string) => {
    setStatus((draft) => {
      draft.generations[presetId] = (draft.generations[presetId] ?? 0) + 1;
    });
  };

  const load = () =>
    (controller ??= import("./sessionController").then(
      ({ createLspSessionController }) =>
        createLspSessionController({
          isLocal: () => !disposed && native(),
          preferences,
          detectBinary: detect,
          resolveRoot: (path, markers) =>
            commands.lspResolveRoot(path, markers),
          hostPid: () => commands.lspHostPid(),
          transport: async () => {
            const [{ ChannelLspTransport }, { spawnLanguageServer }] =
              await Promise.all([
                import("./channelTransport"),
                import("./native"),
              ]);
            let writes: Promise<unknown> = Promise.resolve();
            return new ChannelLspTransport({
              spawn: (config, onMessage, onExit) =>
                spawnLanguageServer(
                  config,
                  { kind: "local" },
                  onMessage,
                  onExit,
                ),
              send: (id, message) => {
                // Requests and didChange notifications must reach stdin in order.
                const next = writes.then(() => commands.lspSend(id, message));
                writes = next.catch(() => {});
                return next;
              },
              kill: (id) => commands.lspKill(id),
            });
          },
          reportError: (title, options) => toast.error(title, options),
          runtime: {
            upsertSession: (session) =>
              setStatus((draft) => {
                draft.sessions[session.key] = session;
              }),
            removeSessionQuiet: (key) =>
              setStatus((draft) => {
                delete draft.sessions[key];
              }),
            removeSession: (key, presetId) => {
              setStatus((draft) => {
                delete draft.sessions[key];
              });
              bumpGeneration(presetId);
            },
            bumpGeneration,
            setFailed: (presetId, reason) =>
              setStatus((draft) => {
                draft.failures[presetId] = reason;
              }),
            clearFailed: (presetId) =>
              setStatus((draft) => {
                delete draft.failures[presetId];
              }),
          },
        }),
    ));

  createEffect(
    () =>
      Object.keys(preferences().lspActivation).filter(
        (id) => preferences().lspActivation[id] === "enabled",
      ),
    (enabled, previous) => {
      for (const id of previous ?? []) {
        if (!enabled.includes(id))
          void controller?.then((service) =>
            service
              .stopPresetSessions(id)
              .then(() => {
                if (!disposed && preferences().lspActivation[id] === "enabled")
                  bumpGeneration(id);
              })
              .catch(service.reportStopFailure),
          );
      }
    },
  );

  createEffect(
    () => preferences().terminalShell,
    (shell, previous) => {
      if (previous === undefined || shell === previous) return;
      // Rust probes follow the configured shell; cached and in-flight results
      // belong to the old shell and must not stick after it changes.
      probeEpoch += 1;
      pending.clear();
      setStatus((draft) => {
        draft.detected = {};
      });
      const commands = [...probed];
      const activation = preferences().lspActivation;
      for (const id of Object.keys(activation)) {
        if (activation[id] === "enabled") bumpGeneration(id);
      }
      for (const command of commands) void detect(command);
    },
  );

  onCleanup(() => {
    disposed = true;
    void controller?.then((service) => service.dispose()).catch(console.error);
  });

  return {
    status,
    detect,
    load,
    preferences,
    isLocal,
  };
}

const LspContext = createContext<ReturnType<typeof createLspRuntime> | null>(
  null,
);

export function LspProvider(props: {
  native: boolean;
  settings?: Settings_Serialize;
  environment?: WorkspaceEnv;
  children: Element;
}) {
  const runtime = createLspRuntime(
    () => props.settings ?? emptyPreferences,
    () => props.native,
    () => props.native && props.environment?.kind === "local",
  );
  return <LspContext value={runtime}>{props.children}</LspContext>;
}

export function useLspRuntime() {
  return useContext(LspContext);
}

export function createEditorLsp(
  input: () => {
    tabId: number;
    path: string;
    langId: string | null;
    ready: boolean;
    environment?: WorkspaceEnv;
    settings?: Settings_Serialize;
    navigate?: (path: string, line: number, column: number) => void;
  },
) {
  const runtime = useLspRuntime();
  const [active, setActive] = createSignal<LspDocHandle>();
  const eligible = createMemo(
    () => {
      const { tabId, path, langId, ready, environment, settings } = input();
      if (!ready || !langId || !runtime || environment?.kind !== "local")
        return null;
      const prefs = settings ?? emptyPreferences;
      const preset = serverForLanguage(
        langId,
        prefs.lspCustomServers,
        prefs.lspActivation,
      );
      if (!preset || prefs.lspActivation[preset.id] !== "enabled") return null;
      return {
        tabId,
        path,
        langId,
        presetId: preset.id,
        generation: runtime.status.generations[preset.id] ?? 0,
      };
    },
    {
      equals: (previous, next) =>
        previous === next ||
        (previous !== null &&
          next !== null &&
          previous.tabId === next.tabId &&
          previous.path === next.path &&
          previous.langId === next.langId &&
          previous.presetId === next.presetId &&
          previous.generation === next.generation),
    },
  );

  createEffect(eligible, (document) => {
    if (!runtime || !document) return;
    let cancelled = false;
    let release: (() => void) | undefined;
    void runtime
      .load()
      .then(async (service) => {
        if (cancelled) return;
        const handle = await service.acquireDocExtension(
          document,
          (path, line, column) => {
            if (!cancelled) input().navigate?.(path, line, column);
          },
        );
        if (!handle) return;
        if (cancelled) handle.release();
        else {
          release = handle.release;
          setActive(handle);
        }
      })
      .catch((error) =>
        toast.error("Could not start language support", {
          description: String(error),
        }),
      );
    return () => {
      cancelled = true;
      setActive(undefined);
      release?.();
    };
  });

  return {
    extension: () => active()?.extension ?? null,
    saved: () => active()?.saved(),
    format: async (view: EditorView) =>
      runtime && active()
        ? (await runtime.load()).lspFormatDocument(view)
        : ("unsupported" as const),
  };
}
