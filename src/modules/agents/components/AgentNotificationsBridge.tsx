import { agentIconKey } from "@/modules/agents/lib/agentIcon";
import {
  decisionSummary,
  latestDecision,
} from "@/modules/mobile/lib/decisions";
import {
  alertEvent,
  forgetAgentSignal,
  notifyPhone,
  recordAgentSignal,
} from "@/modules/mobile/lib/push";
import { currentDecisions } from "@/modules/mobile/phoneDecisions";
import { ORCHESTRA_SPACE_ID } from "@/modules/orchestra/lib/space";
import type { Tab } from "@/modules/tabs";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isSupervised } from "@/modules/orchestra/lib/supervised";
import {
  hasLeaf,
  leafIdForPty,
  leafIds,
  onLongCommand,
  subscribeAgentSignals,
} from "@/modules/terminal";
import { useEffect, useRef } from "react";
import { displayAgent } from "../lib/format";
import { buildLongCommandMessage } from "../lib/longCommand";
import { maybeTriggerManagedReview } from "../lib/review";
import { routeAgentNotification } from "../lib/route";
import type { AgentSession, AgentSignal } from "../lib/types";
import { useWindowFocus } from "../lib/useWindowFocus";
import { useAgentStore } from "../store/agentStore";
import { useManagedAgentsStore } from "../store/managedAgentsStore";

type Activate = (tabId: number, leafId: number) => void;
type Ctx = {
  tabs: Tab[];
  activeId: number;
  focused: boolean;
  onActivate: Activate;
};

function tabInfo(
  tabs: Tab[],
  leafId: number,
): { tabId: number; title: string } | null {
  for (const t of tabs) {
    if (t.kind === "terminal" && hasLeaf(t.paneTree, leafId)) {
      return { tabId: t.id, title: t.title };
    }
  }
  return null;
}

function route(
  session: AgentSession,
  kind: "attention" | "finished",
  ctx: Ctx,
): void {
  const info = tabInfo(ctx.tabs, session.leafId);
  const name = displayAgent(session.agent);
  const heading =
    kind === "attention" ? `${name} needs your input` : `${name} finished`;

  routeAgentNotification({
    source: "terminal",
    agent: session.agent,
    kind,
    title: heading,
    body: info?.title,
    focused: ctx.focused,
    visible: ctx.activeId === session.tabId,
    // Stop fires every turn, so finished only updates the bell; attention toasts.
    allowToast: kind === "attention",
    tabId: session.tabId,
    leafId: session.leafId,
    onActivate: () => ctx.onActivate(session.tabId, session.leafId),
  });

  // Private tabs never leave the machine, so their agents never reach the phone.
  const tab = ctx.tabs.find((t) => t.id === session.tabId);
  if (tab?.kind === "terminal" && !tab.private) {
    // A permission request says what it wants; other alerts name the tab.
    const asking =
      kind === "attention"
        ? latestDecision(currentDecisions(), session.leafId)
        : null;
    notifyPhone({
      kind,
      title: heading,
      body: asking ? decisionSummary(asking) : info?.title,
      leaf: session.leafId,
      agent: agentIconKey(session.agent) || "agent",
      event: alertEvent(session.leafId, kind),
    });
  }
}

function handleSignal(sig: AgentSignal, ctx: Ctx): void {
  const leafId = leafIdForPty(sig.id);
  if (leafId === null) return;
  const store = useAgentStore.getState();

  switch (sig.kind) {
    case "started": {
      const info = tabInfo(ctx.tabs, leafId);
      if (!info) return;
      store.start(leafId, info.tabId, sig.agent ?? "agent");
      return;
    }
    case "working":
      store.setStatus(leafId, "working");
      return;
    case "attention": {
      store.setStatus(leafId, "waiting");
      recordAgentSignal(leafId, "attention");
      const session = store.sessions[leafId];
      // A supervisor answers its board workers; only the Console reaches you.
      const answered = ctx.tabs.some(
        (t) =>
          t.id === session?.tabId &&
          t.kind === "terminal" &&
          isSupervised(t.board?.run) &&
          leafIds(t.paneTree)[0] !== leafId,
      );
      if (session && !answered) route(session, "attention", ctx);
      return;
    }
    case "finished": {
      store.setStatus(leafId, "waiting");
      recordAgentSignal(leafId, "finished");
      const session = store.sessions[leafId];
      // Orchestra workers report through `task wait` or their board tile.
      const worker = ctx.tabs.some(
        (t) =>
          t.id === session?.tabId &&
          (t.spaceId === ORCHESTRA_SPACE_ID ||
            (t.kind === "terminal" && t.board !== undefined)),
      );
      if (session && !worker) route(session, "finished", ctx);
      maybeTriggerManagedReview(leafId);
      return;
    }
    case "exited":
      store.finish(leafId);
      forgetAgentSignal(leafId);
      useManagedAgentsStore.getState().remove(leafId);
      return;
  }
}

export function AgentNotificationsBridge({
  tabs,
  activeId,
  onActivate,
}: {
  tabs: Tab[];
  activeId: number;
  onActivate: Activate;
}) {
  const focused = useWindowFocus();
  const ctxRef = useRef<Ctx>({ tabs, activeId, focused, onActivate });
  ctxRef.current = { tabs, activeId, focused, onActivate };

  // A pane closed while its agent ran never reports an exit, so its entry
  // would stay "working" or "waiting" for good. It goes with the pane.
  useEffect(() => {
    const store = useAgentStore.getState();
    const open = new Set(
      tabs.flatMap((t) => (t.kind === "terminal" ? leafIds(t.paneTree) : [])),
    );
    for (const leaf of Object.keys(store.sessions).map(Number)) {
      if (open.has(leaf)) continue;
      store.finish(leaf);
      forgetAgentSignal(leaf);
      useManagedAgentsStore.getState().remove(leaf);
    }
  }, [tabs]);

  // Shares the terminal module's single `terax:agent-signal` listener.
  useEffect(
    () =>
      subscribeAgentSignals((signal) =>
        handleSignal(signal as AgentSignal, ctxRef.current),
      ),
    [],
  );

  useEffect(
    () =>
      onLongCommand((e) => {
        const ctx = ctxRef.current;
        const tab = ctx.tabs.find(
          (t) => t.kind === "terminal" && hasLeaf(t.paneTree, e.leafId),
        );
        if (!tab) return;
        const message = buildLongCommandMessage({
          command: e.command,
          exitCode: e.exitCode,
          durationMs: e.durationMs,
          thresholdSeconds:
            usePreferencesStore.getState().notifyLongCommandsSeconds,
          isPrivate: tab.kind === "terminal" && tab.private === true,
        });
        if (!message) return;
        routeAgentNotification({
          source: "terminal",
          agent: "command",
          kind: message.kind,
          title: message.title,
          body: message.body,
          focused: ctx.focused,
          visible: ctx.activeId === tab.id,
          allowToast: true,
          tabId: tab.id,
          leafId: e.leafId,
          onActivate: () => ctx.onActivate(tab.id, e.leafId),
        });
      }),
    [],
  );

  return null;
}
