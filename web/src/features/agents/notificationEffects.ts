import type { NotificationEffect } from "@/core/commands";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";

export async function listenForAgentNotificationEffects(
  showToast: (notification: NotificationEffect["notification"]) => void,
): Promise<UnlistenFn> {
  let active = true;
  const unlisten = await getCurrentWebviewWindow().listen<NotificationEffect>(
    "terax:agent-notification-effect",
    ({ payload }) => {
      if (!active || payload.delivery === "bell") return;
      if (payload.sound) {
        void import("@legacy/modules/agents/lib/sound")
          .then(({ playAgentNotificationSound }) => {
            if (active) playAgentNotificationSound();
          })
          .catch(() => {});
      }
      if (payload.delivery === "toast") showToast(payload.notification);
    },
  );
  return () => {
    if (!active) return;
    active = false;
    unlisten();
  };
}
