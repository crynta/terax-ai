import { usePreferencesStore } from "@/modules/settings/preferences";
import { showAgentToast } from "../components/AgentToast";
import { useAgentStore } from "../store/agentStore";
import { resolveAgentNotificationDelivery } from "./delivery";
import { macResting } from "./macRest";
import { createAgentNotificationGate } from "./notificationGate";
import { osNotify } from "./notify";
import { playAgentNotificationSound } from "./sound";
import type { AgentSource, NotificationKind } from "./types";

const shouldDeliver = createAgentNotificationGate();

type RouteArgs = {
  source: AgentSource;
  agent: string;
  kind: NotificationKind;
  title: string;
  body?: string;
  focused: boolean;
  /** True when the user is currently looking at this agent. */
  visible: boolean;
  /** Allow an in-app toast when focused but not looking at the agent. */
  allowToast: boolean;
  tabId?: number;
  leafId?: number;
  onActivate: () => void;
};

export function routeAgentNotification({
  source,
  agent,
  kind,
  title,
  body,
  focused,
  visible,
  allowToast,
  tabId = 0,
  leafId = 0,
  onActivate,
}: RouteArgs): void {
  const preferences = usePreferencesStore.getState();
  if (!preferences.agentNotifications) return;
  const delivery = resolveAgentNotificationDelivery({
    focused,
    visible,
    allowToast,
  });
  if (delivery === "none") return;
  if (!shouldDeliver({ source, agent, kind, tabId, leafId })) return;

  useAgentStore
    .getState()
    .pushNotification({ source, agent, kind, tabId, leafId });

  // The bell keeps the alert either way; Rest mode only holds back the system
  // notification and the sound.
  if (delivery === "native") {
    void macResting().then(async (resting) => {
      if (resting) return;
      const result = await osNotify(title, body ?? agent);
      if (
        result === "requested" &&
        usePreferencesStore.getState().agentNotificationSound
      ) {
        playAgentNotificationSound();
      }
    });
    return;
  }
  if (delivery === "toast") {
    if (preferences.agentNotificationSound) {
      void macResting().then((resting) => {
        if (!resting) playAgentNotificationSound();
      });
    }
    showAgentToast({ agent, title, body, onActivate });
  }
}
