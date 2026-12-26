import { isTauri } from "@tauri-apps/api/core";

function logWindowError(source: string, reason: unknown) {
  const stack = reason instanceof Error ? reason.stack : undefined;
  const message =
    stack ?? (reason instanceof Error ? reason.message : String(reason));
  void import("./releaseLog")
    .then(({ writeReleaseError }) =>
      writeReleaseError(source, message, stack !== undefined),
    )
    .catch(console.error);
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
