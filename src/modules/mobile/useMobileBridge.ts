import { acknowledgeLeaves, noteRemoteInput } from "@/modules/agent-list";
import { useAgentMarks } from "@/modules/agent-list/marksStore";
import {
  AGENT_LAUNCHERS,
  type AgentLauncherId,
  displayAgent,
  findAgentLauncher,
  validateAgentLaunchCommand,
} from "@/modules/agents";
import { agentIconKey } from "@/modules/agents/lib/agentIcon";
import { resolveAgentDecision } from "@/modules/control/agents";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useSpaces } from "@/modules/spaces";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import { leafIds } from "@/modules/terminal/lib/panes";
import {
  getLeafBlockMode,
  leafCwd,
  leafScreen,
  pasteToLeaf,
  scrollLeafProgram,
  submitToLeaf,
  whenSessionReady,
  writeToSession,
} from "@/modules/terminal/lib/terminalSessionApi";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { type RefObject, useEffect, useMemo } from "react";
import { currentPhoneSessions } from "./agentSessions";
import { connectAgentTimeline, currentTimeline } from "./agentTimeline";
import { phoneStatus } from "./lib/agentSessions";
import type { PaneLabel } from "./lib/dash";
import { parseDecide } from "./lib/decisions";
import { type SendIO, sendText } from "./lib/send";
import {
  closeRefusal,
  describeTerminals,
  keySequence,
  type MobileAgent,
  type MobileLauncher,
  type MobileReply,
  MobileRequestError,
  type MobileTerminal,
  failedReply,
  openFromCwd,
  parseOpen,
  parseScreen,
  parseScroll,
  parseSend,
  privateLeafIds,
  requireTerminal,
  screenHash,
} from "./lib/protocol";
import {
  MOBILE_OFF,
  MOBILE_STATUS_EVENT,
  type MobileStatus,
} from "./lib/status";
import { connectPhoneDecisions, currentDecisions } from "./phoneDecisions";
import { createWatchServer } from "./watchServer";

type MobileRequest = { id: number; method: string; params: unknown };

/** The theme engine writes the light/dark class and the colour variables onto the root. */
function themeKey(): string {
  const root = document.documentElement;
  return `${root.className}\u0000${root.style.cssText}`;
}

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

const TERMINAL_INPUT: SendIO = {
  atPrompt: (leaf) => getLeafBlockMode(leaf) === "prompt",
  submit: submitToLeaf,
  paste: pasteToLeaf,
  write: writeToSession,
};

function phoneAgents(): Record<number, MobileAgent> {
  const agents: Record<number, MobileAgent> = {};
  for (const [leaf, session] of Object.entries(currentPhoneSessions())) {
    agents[Number(leaf)] = {
      agent: session.agent,
      status: phoneStatus(session.phase),
    };
  }
  return agents;
}

/** The tab a pane runs in, as the phone names it. */
function paneLabel(tabs: readonly Tab[], leaf: number): PaneLabel | null {
  for (const tab of tabs) {
    if (tab.kind !== "terminal") continue;
    const leaves = leafIds(tab.paneTree);
    const index = leaves.indexOf(leaf);
    if (index < 0) continue;
    const space = useSpaces.getState().spaces.find((s) => s.id === tab.spaceId);
    return {
      title: leaves.length > 1 ? `${tab.title} ${index + 1}` : tab.title,
      space: space?.name ?? "Default",
      open: true,
      private: tab.private === true,
    };
  }
  return null;
}

type Handlers = Omit<Options, "tabs"> & {
  watch: (params: unknown) => Promise<unknown>;
};

function phoneList(options: Omit<Options, "tabs">) {
  const terminals = describeTerminals(
    options.tabsRef.current ?? [],
    options.activeTabIdRef.current ?? 0,
    phoneAgents(),
    displayAgent,
    useSpaces.getState().spaces,
    agentIconKey,
  );
  const spaces = useSpaces
    .getState()
    .spaces.map(({ id, name }) => ({ id, name }));
  return { terminals, spaces, launchers: LAUNCHERS };
}

async function decide(params: unknown, terminals: readonly MobileTerminal[]) {
  const leaves = new Set(terminals.map((terminal) => terminal.leaf));
  const { id, answer } = parseDecide(params, currentDecisions(), leaves);
  const answered = await resolveAgentDecision(id, answer);
  if (!answered) {
    throw new MobileRequestError("This request was already answered.");
  }
  return { ok: true };
}

function handle(request: MobileRequest, options: Handlers): unknown {
  const { terminals, spaces, launchers } = phoneList(options);
  switch (request.method) {
    case "list":
      return { terminals, spaces, launchers };
    case "watch":
      return options.watch(request.params);
    case "decide":
      return decide(request.params, terminals);
    case "close": {
      const { leaf } = requireTerminal(request.params, terminals);
      const refusal = closeRefusal(options.tabsRef.current ?? [], leaf);
      if (refusal) throw new MobileRequestError(refusal);
      options.closePane(leaf);
      return { ok: true };
    }
    case "open": {
      const { spaceId, launcher, from } = parseOpen(
        request.params,
        spaces,
        LAUNCHERS,
        terminals,
      );
      const allSpaces = useSpaces.getState().spaces;
      const space = allSpaces.find((s) => s.id === spaceId);
      const envKey = (id: string) =>
        JSON.stringify(allSpaces.find((s) => s.id === id)?.env ?? null);
      const cwd =
        from === null
          ? (space?.root ?? undefined)
          : openFromCwd(
              options.tabsRef.current ?? [],
              from,
              spaceId,
              leafCwd,
              (a, b) => envKey(a) === envKey(b),
            );
      const title = launcher
        ? findAgentLauncher(launcher as AgentLauncherId).label
        : "shell";
      const { leafIds } = options.openTab(cwd, title, 1, {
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
      noteRemoteInput();
      const sent = sendText(TERMINAL_INPUT, leaf, text, enter);
      if (sent !== "sent") {
        throw new MobileRequestError("terminal is not accepting input");
      }
      return { ok: true };
    }
    case "key": {
      const { leaf } = requireTerminal(request.params, terminals);
      noteRemoteInput();
      if (!writeToSession(leaf, keySequence(request.params))) {
        throw new MobileRequestError("terminal is not accepting input");
      }
      return { ok: true };
    }
    case "scroll": {
      const terminal = requireTerminal(request.params, terminals);
      const steps = parseScroll(request.params);
      noteRemoteInput();
      return {
        ok: !terminal.cold && scrollLeafProgram(terminal.leaf, steps),
      };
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

  // Agents hold permission requests for the phone, and the dashboard follows their turns, only
  // while phone access runs.
  useEffect(() => {
    let disposed = false;
    let disconnect: (() => void) | null = null;
    const apply = (status: MobileStatus) => {
      if (disposed) return;
      if (status.running && !disconnect) {
        const stopDecisions = connectPhoneDecisions();
        const stopTimeline = connectAgentTimeline((leaf) =>
          paneLabel(tabsRef.current ?? [], leaf),
        );
        disconnect = () => {
          stopDecisions();
          stopTimeline();
        };
      }
      if (!status.running && disconnect) {
        disconnect();
        disconnect = null;
      }
    };
    let unlisten: (() => void) | undefined;
    void listen<MobileStatus>(MOBILE_STATUS_EVENT, ({ payload }) =>
      apply(payload),
    ).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    void invoke<MobileStatus>("mobile_status")
      .then(apply)
      .catch(() => apply(MOBILE_OFF));
    return () => {
      disposed = true;
      unlisten?.();
      disconnect?.();
    };
  }, [tabsRef]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    const base = { tabsRef, activeTabIdRef, warmTab, openTab, closePane };
    const watches = createWatchServer({
      list: () => phoneList(base),
      decisions: currentDecisions,
      agentKey: (agent) => agentIconKey(agent) || "agent",
      warmTab,
      // Looking from the phone is a visit, like on the desktop: it also ends an unread mark.
      seen: (leaves) => {
        acknowledgeLeaves(leaves);
        useAgentMarks.getState().clearUnread(leaves);
      },
      themeKey,
      dash: {
        sessions: currentPhoneSessions,
        timeline: currentTimeline,
        labelAgent: displayAgent,
      },
    });
    const options: Handlers = { ...base, watch: watches.watch };
    // A reply can lose the race with phone access stopping; native then has nobody to give it to.
    const respond = (id: number, reply: MobileReply) =>
      void invoke("mobile_respond", { requestId: id, reply }).catch(() => {});
    let unlistenStatus: (() => void) | undefined;
    void listen<MobileStatus>(MOBILE_STATUS_EVENT, ({ payload }) => {
      if (!payload.running) watches.reset();
    }).then((stop) => {
      if (disposed) stop();
      else unlistenStatus = stop;
    });
    void listen<MobileRequest>("terax:mobile-request", ({ payload }) => {
      let result: unknown;
      try {
        result = handle(payload, options);
      } catch (error) {
        respond(payload.id, failedReply(error));
        return;
      }
      if (!(result instanceof Promise)) {
        respond(payload.id, { ok: true, result });
        return;
      }
      result.then(
        (value) => respond(payload.id, { ok: true, result: value }),
        (error) => respond(payload.id, failedReply(error)),
      );
    }).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    return () => {
      disposed = true;
      unlisten?.();
      unlistenStatus?.();
      watches.dispose();
    };
  }, [tabsRef, activeTabIdRef, warmTab, openTab, closePane]);
}
