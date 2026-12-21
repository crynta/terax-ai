import { commands as editorCommands } from "@/core/editorBindings";
import {
  commands,
  type Settings_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import { toast } from "@/ui/toast";
import {
  createContext,
  createEffect,
  createStore,
  type Element,
  onCleanup,
  useContext,
} from "solid-js";
import type { LspRuntimeSession } from "./sessionController";

export type LspPreferences = Pick<
  Settings_Serialize,
  "lspActivation" | "lspCustomServers"
>;

export const emptyLspPreferences: LspPreferences = {
  lspActivation: {},
  lspCustomServers: [],
};

function createLspRuntime(
  preferences: () => LspPreferences,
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
    if (!force && Object.hasOwn(status.detected, command))
      return Promise.resolve(status.detected[command]);
    const handle = editorCommands
      .lspProbe(command, force)
      .catch((error: unknown) => {
        if (force) throw error;
        return null;
      })
      .then((path) => {
        setStatus((draft) => {
          draft.detected[command] = path;
        });
        return path;
      })
      .finally(() => pending.delete(command));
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
    () => props.settings ?? emptyLspPreferences,
    () => props.native,
    () => props.native && props.environment?.kind === "local",
  );
  return <LspContext value={runtime}>{props.children}</LspContext>;
}

export function useLspRuntime() {
  return useContext(LspContext);
}
