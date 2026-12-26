import { commands } from "@/core/commands";
import { LSP_SERVER_FOUND } from "@/core/lspPresets";
import { toast } from "@/ui/toast";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  createLspSessionController,
  type LspRuntimeSession,
} from "./sessionController";

type Platform = Parameters<typeof createLspSessionController>[0];

type NativeOptions = Pick<
  Platform,
  "isLocal" | "preferences" | "detectBinary"
> & {
  setStatus(
    change: (draft: {
      sessions: Record<string, LspRuntimeSession>;
      failures: Record<string, string>;
    }) => void,
  ): void;
  bumpGeneration(id: string): void;
  onFound(id: string): void;
  onListening(stop: UnlistenFn): void;
};

// Register before the first probe so an installation during startup cannot be missed.
export function createNativeController({
  onFound,
  onListening,
  detectBinary,
  setStatus,
  bumpGeneration,
  ...platform
}: NativeOptions) {
  const registration = platform.isLocal()
    ? listen<string>(LSP_SERVER_FOUND, ({ payload }) => onFound(payload))
        .then(onListening)
        .catch(console.error)
    : undefined;
  return createLspSessionController({
    ...platform,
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
    async detectBinary(command) {
      await registration;
      return detectBinary(command);
    },
    resolveRoot: (path, markers) => commands.lspResolveRoot(path, markers),
    hostPid: () => commands.lspHostPid(),
    transport: async () => {
      const [{ ChannelLspTransport }, { spawnLanguageServer }] =
        await Promise.all([import("./channelTransport"), import("./native")]);
      let writes: Promise<unknown> = Promise.resolve();
      return new ChannelLspTransport({
        spawn: (config, onMessage, onExit) =>
          spawnLanguageServer(config, { kind: "local" }, onMessage, onExit),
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
  });
}
