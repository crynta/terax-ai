import { commands as editorCommands } from "@/core/editorBindings";
import {
  commands,
  type Settings_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { toast } from "@/ui/toast";
import type { EditorView } from "@codemirror/view";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { serverById, serverForLanguage } from "@/core/lspPresets";
import {
  createContext,
  createEffect,
  createMemo,
  createSignal,
  createStore,
  type Element,
  onCleanup,
  untrack,
  useContext,
} from "solid-js";
import type { LspDocHandle, LspRuntimeSession } from "./sessionController";

type Preferences = Pick<
  Settings_Serialize,
  "lspActivation" | "lspCustomServers"
>;
const emptyPreferences: Preferences = {
  lspActivation: {},
  lspCustomServers: [],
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
  const pending = new Map<
    string,
    {
      refresh: false | "probe" | "path";
      notified?: Set<string>;
      promise: Promise<string | null>;
    }
  >();
  const refreshOnUse = new Set<string>();
  const deferred = new Map<string, string>();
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
    const refreshProbe = refreshOnUse.delete(command);
    const refresh = force ? "path" : refreshProbe && "probe";
    if (
      current &&
      (!refresh || current.refresh === refresh || current.refresh === "path")
    )
      return force ? current.promise : current.promise.catch(() => null);
    if (!refresh) {
      const cached = untrack(() =>
        Object.hasOwn(status.detected, command)
          ? status.detected[command]
          : undefined,
      );
      if (cached !== undefined) return Promise.resolve(cached);
    }
    const lookup = force
      ? commands.lspDetect({ recheck: command })
      : editorCommands.lspProbe(command, refreshProbe);
    const handle = lookup
      .catch((error: unknown) => {
        if (force) throw error;
        return null;
      })
      .then((path) => {
        if (pending.get(command)?.promise !== handle) return path;
        setStatus((draft) => {
          draft.detected[command] = path;
        });
        return path;
      })
      .finally(() => {
        if (pending.get(command)?.promise === handle) pending.delete(command);
      });
    pending.set(command, { refresh, promise: handle });
    return handle;
  };

  const bumpGeneration = (presetId: string) => {
    setStatus((draft) => {
      draft.generations[presetId] = (draft.generations[presetId] ?? 0) + 1;
    });
  };

  let stopListening: UnlistenFn | undefined;
  const enabledCommand = (id: string) => {
    if (disposed) return;
    const prefs = untrack(preferences);
    if (prefs.lspActivation[id] === "enabled")
      return serverById(id, prefs.lspCustomServers)?.command;
  };
  const refreshMissing = async (
    id: string,
    reason: "activation" | "detected",
  ) => {
    const command = enabledCommand(id);
    if (!command) return;
    const probe = pending.get(command);
    if (probe?.refresh) {
      probe.notified ??= new Set();
      if (probe.notified.has(id)) return;
      probe.notified.add(id);
      const path = await probe.promise.catch(() => null);
      if (path || enabledCommand(id) !== command) return;
    }
    if (
      untrack(() => status.detected[command]) ||
      pending.get(command)?.refresh
    )
      return;
    if (!untrack(isLocal)) {
      deferred.set(id, command);
      return;
    }
    refreshOnUse.add(command);
    if (reason === "detected" || probe?.refresh) bumpGeneration(id);
  };

  createEffect(isLocal, (local) => {
    if (!local) return;
    for (const [id, command] of deferred) {
      if (enabledCommand(id) === command) void refreshMissing(id, "detected");
    }
    deferred.clear();
  });

  const load = () =>
    (controller ??= import("./nativeController").then(
      ({ createNativeController }) =>
        createNativeController({
          isLocal: () => !disposed && native(),
          preferences,
          detectBinary: (command) =>
            disposed ? Promise.resolve(null) : detect(command),
          onFound: (id) => void refreshMissing(id, "detected"),
          onListening(stop) {
            if (disposed) stop();
            else stopListening = stop;
          },
          setStatus,
          bumpGeneration,
        }),
    ));

  createEffect(
    () =>
      Object.keys(preferences().lspActivation).filter(
        (id) => preferences().lspActivation[id] === "enabled",
      ),
    (enabled, previous) => {
      if (previous) {
        for (const id of enabled)
          if (!previous.includes(id)) void refreshMissing(id, "activation");
      }
      for (const id of previous ?? []) {
        if (!enabled.includes(id)) {
          deferred.delete(id);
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
      }
    },
  );

  onCleanup(() => {
    disposed = true;
    stopListening?.();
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
