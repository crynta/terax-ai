import type { MobilePrefs } from "./config";

const OWNER_ID = /^\d{1,15}$/;

/** `mobile_set_telegram`'s arguments. */
export function telegramArgs(
  prefs: Pick<MobilePrefs, "mobileTelegramOwnerId" | "mobileTelegramSignIn">,
): {
  ownerId: string | null;
  signIn: boolean;
} {
  const owner = prefs.mobileTelegramOwnerId.trim();
  return {
    ownerId: OWNER_ID.test(owner) ? owner : null,
    signIn: prefs.mobileTelegramSignIn,
  };
}

/** `mobile_set_alert_channels`'s arguments. */
export function alertChannelArgs(
  prefs: Pick<MobilePrefs, "mobileAlertsApp" | "mobileAlertsTelegram">,
): {
  app: boolean;
  telegram: boolean;
} {
  return { app: prefs.mobileAlertsApp, telegram: prefs.mobileAlertsTelegram };
}
