import { usePreferencesStore } from "@/modules/settings/preferences";
import { invoke } from "@tauri-apps/api/core";
import { useEffect } from "react";
import { alertChannelArgs, telegramArgs } from "./lib/nativePrefs";

/**
 * Tells the native side the phone choices it enforces on its own: MenuTools sharing, Telegram
 * sign-in and owner, and which alert channels to use. Native holds the safe value (no sharing,
 * no Telegram sign-in, web push only) until told, so nothing is reported before the stored
 * choices have loaded; it applies whether or not the phone panel was ever opened.
 */
export function useMobileNativePrefs(): void {
  const hydrated = usePreferencesStore((s) => s.hydrated);
  const shared = usePreferencesStore((s) => s.mobileShareMac);
  const ownerId = usePreferencesStore((s) => s.mobileTelegramOwnerId);
  const signIn = usePreferencesStore((s) => s.mobileTelegramSignIn);
  const app = usePreferencesStore((s) => s.mobileAlertsApp);
  const telegram = usePreferencesStore((s) => s.mobileAlertsTelegram);

  useEffect(() => {
    if (!hydrated) return;
    void invoke("mobile_set_mac_sharing", { shared }).catch(() => {});
  }, [shared, hydrated]);

  useEffect(() => {
    if (!hydrated) return;
    const args = telegramArgs({
      mobileTelegramOwnerId: ownerId,
      mobileTelegramSignIn: signIn,
    });
    void invoke("mobile_set_telegram", args).catch((error) => {
      console.warn("[terax] could not report Telegram settings:", error);
    });
  }, [ownerId, signIn, hydrated]);

  useEffect(() => {
    if (!hydrated) return;
    const args = alertChannelArgs({
      mobileAlertsApp: app,
      mobileAlertsTelegram: telegram,
    });
    void invoke("mobile_set_alert_channels", args).catch((error) => {
      console.warn("[terax] could not report alert channels:", error);
    });
  }, [app, telegram, hydrated]);
}
