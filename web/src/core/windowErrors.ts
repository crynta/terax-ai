import { isTauri } from "@tauri-apps/api/core";

function logWindowError(source: string, reason: unknown, event?: ErrorEvent) {
  const failure = reason instanceof Error ? reason : undefined;
  const message = failure?.message ?? String(reason);
  const stack = failure?.stack;
  const name = failure?.name;
  void import("./releaseLog")
    .then(({ writeReleaseError }) =>
      writeReleaseError(source, message, stack, name, event),
    )
    .catch(console.error);
}

export function installWindowErrorLogging() {
  if (!import.meta.env.PROD || !isTauri()) return;
  const onError = (event: ErrorEvent) =>
    logWindowError("error", event.error ?? event.message, event);
  const onRejection = (event: PromiseRejectionEvent) =>
    logWindowError("unhandled rejection", event.reason);
  window.addEventListener("error", onError);
  window.addEventListener("unhandledrejection", onRejection);
  return () => {
    window.removeEventListener("error", onError);
    window.removeEventListener("unhandledrejection", onRejection);
  };
}
