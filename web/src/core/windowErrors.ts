import { isTauri } from "@tauri-apps/api/core";
import { error } from "@tauri-apps/plugin-log";

function logWindowError(source: string, reason: unknown) {
  const message =
    reason instanceof Error ? (reason.stack ?? reason.message) : String(reason);
  const redacted = message.replace(/\bhttps?:\/\/[^\s"<>]+/gi, (url) =>
    url
      .replace(/^(https?:\/\/)[^/?#]*@/i, "$1[redacted]@")
      .replace(/([?#]).+/, "$1[redacted]"),
  );
  void error(`[webview] ${source}: ${redacted}`).catch(console.error);
}

export function installWindowErrorLogging() {
  if (!import.meta.env.PROD || !isTauri()) return;
  const onError = (event: ErrorEvent) =>
    logWindowError("error", event.error ?? event.message);
  const onRejection = (event: PromiseRejectionEvent) =>
    logWindowError("unhandled rejection", event.reason);
  window.addEventListener("error", onError);
  window.addEventListener("unhandledrejection", onRejection);
  return () => {
    window.removeEventListener("error", onError);
    window.removeEventListener("unhandledrejection", onRejection);
  };
}
