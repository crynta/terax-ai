import {
  AGENT_LAUNCHERS,
  type AgentLauncherId,
  displayAgent,
  findAgentLauncher,
  useAgentStore,
  validateAgentLaunchCommand,
} from "@/modules/agents";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useSpaces } from "@/modules/spaces";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import {
  getLeafBlockMode,
  leafScreen,
  pasteIntoSession,
  submitToLeaf,
  whenSessionReady,
  writeToSession,
} from "@/modules/terminal/lib/terminalSessionApi";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type RefObject, useEffect, useMemo } from "react";
import {
  closeRefusal,
  describeTerminals,
  keySequence,
  type MobileAgent,
  type MobileLauncher,
  MobileRequestError,
  parseOpen,
  parseScreen,
  phoneStatus,
  parseSend,
  privateLeafIds,
  requireTerminal,
  screenHash,
} from "./lib/protocol";
import { agentAskedLast } from "./lib/push";

type MobileRequest = { id: number; method: string; params: unknown };

type OpenTab = (
  cwd: string | undefined,
  title: string,
  instances: 1,
  options: { spaceId: string; activate: false },
) => { tabId: number; leafIds: number[] };

type Options = {
  tabs: readonly Tab[];
  tabsRef: RefObject<Tab[]>;
  activeTabIdRef: RefObject<number>;
  warmTab: (tabId: number) => void;
  /** Adds a terminal tab to a space without changing what the desktop shows. */
  openTab: OpenTab;
  /** Closes one pane, or its tab when it was the only pane. */
  closePane: (leafId: number) => void;
};

const LAUNCHERS: readonly MobileLauncher[] = AGENT_LAUNCHERS.map(
  ({ id, label }) => ({ id, label }),
);

/** Same steps as the desktop launcher: hooks first, then the saved command. */
function startAgent(leaf: number, launcher: AgentLauncherId): void {
  const saved =
    usePreferencesStore.getState().agentLaunchCommands?.[launcher] ??
    findAgentLauncher(launcher).defaultCommand;
  const command = validateAgentLaunchCommand(saved);
  if (!command.ok) return;
  const hooksReady = findAgentLauncher(launcher).supportsHooks
    ? invoke("agent_enable_hooks", { agent: launcher }).catch((error) => {
        console.warn(`[terax] could not enable ${launcher} hooks:`, error);
      })
    : Promise.resolve();
  void (async () => {
    await Promise.all([whenSessionReady(leaf), hooksReady]);
    if (!writeToSession(leaf, `${command.command}\r`)) {
      console.error(`[terax] phone terminal ${leaf} closed before launch`);
    }
  })();
}

function sendText(leaf: number, text: string, enter: boolean): boolean {
  if (enter && getLeafBlockMode(leaf) === "prompt") {
    submitToLeaf(leaf, text);
    return true;
  }
  if (text.includes("\n")) {
    if (!pasteIntoSession(leaf, text)) return false;
    return enter ? writeToSession(leaf, "\r") : true;
  }
  return writeToSession(leaf, enter ? `${text}\r` : text);
}

function phoneAgents(): Record<number, MobileAgent> {
  const agents: Record<number, MobileAgent> = {};
  for (const [leaf, session] of Object.entries(
    useAgentStore.getState().sessions,
  )) {
    agents[Number(leaf)] = {
      agent: session.agent,
      status: phoneStatus(session.status, agentAskedLast(session.leafId)),
    };
  }
  return agents;
}

function handle(
  request: MobileRequest,
  options: Omit<Options, "tabs">,
): unknown {
  const terminals = describeTerminals(
    options.tabsRef.current ?? [],
    options.activeTabIdRef.current ?? 0,
    phoneAgents(),
    displayAgent,
    useSpaces.getState().spaces,
  );
  const spaces = useSpaces
    .getState()
    .spaces.map(({ id, name }) => ({ id, name }));
  switch (request.method) {
    case "list":
      return { terminals, spaces, launchers: LAUNCHERS };
    case "close": {
      const { leaf } = requireTerminal(request.params, terminals);
      const refusal = closeRefusal(options.tabsRef.current ?? [], leaf);
      if (refusal) throw new MobileRequestError(refusal);
      options.closePane(leaf);
      return { ok: true };
    }
    case "open": {
      const { spaceId, launcher } = parseOpen(
        request.params,
        spaces,
        LAUNCHERS,
      );
      const space = useSpaces.getState().spaces.find((s) => s.id === spaceId);
      const title = launcher
        ? findAgentLauncher(launcher as AgentLauncherId).label
        : "shell";
      const { leafIds } = options.openTab(space?.root ?? undefined, title, 1, {
        spaceId,
        activate: false,
      });
      const leaf = leafIds[0];
      if (launcher) startAgent(leaf, launcher as AgentLauncherId);
      return { leaf };
    }
    case "screen": {
      const terminal = requireTerminal(request.params, terminals);
      const { lines, since } = parseScreen(request.params);
      if (terminal.cold) options.warmTab(terminal.tab);
      const screen = terminal.cold ? null : leafScreen(terminal.leaf, lines);
      if (!screen) return { starting: true };
      const hash = screenHash(screen.text, screen.cols);
      if (hash === since) return { unchanged: true, hash };
      return { text: screen.text, cols: screen.cols, hash };
    }
    case "send": {
      const { leaf } = requireTerminal(request.params, terminals);
      const { text, enter } = parseSend(request.params);
      if (!sendText(leaf, text, enter)) {
        throw new MobileRequestError("terminal is not accepting input");
      }
      return { ok: true };
    }
    case "key": {
      const { leaf } = requireTerminal(request.params, terminals);
      if (!writeToSession(leaf, keySequence(request.params))) {
        throw new MobileRequestError("terminal is not accepting input");
      }
      return { ok: true };
    }
    default:
      throw new MobileRequestError("unknown method");
  }
}

export function useMobileBridge({
  tabs,
  tabsRef,
  activeTabIdRef,
  warmTab,
  openTab,
  closePane,
}: Options): void {
  // MenuTools sessions are linked to panes natively; it must know which are private.
  const privateKey = useMemo(() => privateLeafIds(tabs).join(","), [tabs]);
  useEffect(() => {
    const panes = privateKey ? privateKey.split(",").map(Number) : [];
    void invoke("mobile_set_private_panes", { panes }).catch((error) => {
      console.warn("[terax] could not report private panes:", error);
    });
  }, [privateKey]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<MobileRequest>("terax:mobile-request", ({ payload }) => {
      let reply: { ok: boolean; result?: unknown; error?: string };
      try {
        reply = {
          ok: true,
          result: handle(payload, {
            tabsRef,
            activeTabIdRef,
            warmTab,
            openTab,
            closePane,
          }),
        };
      } catch (error) {
        reply = {
          ok: false,
          error:
            error instanceof MobileRequestError
              ? error.message
              : "request failed",
        };
        if (!(error instanceof MobileRequestError)) {
          console.error("[terax] phone request failed:", error);
        }
      }
      void invoke("mobile_respond", { requestId: payload.id, reply });
    }).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [tabsRef, activeTabIdRef, warmTab, openTab, closePane]);
}
