import { isTauri } from "@tauri-apps/api/core";

function logWindowError(event: ErrorEvent | PromiseRejectionEvent) {
  void import("./releaseLog")
    .then(({ writeReleaseError }) => writeReleaseError(event))
    .catch(console.error);
}

export function installWindowErrorLogging() {
  if (!import.meta.env.PROD || !isTauri()) return;
  window.addEventListener("error", logWindowError);
  window.addEventListener("unhandledrejection", logWindowError);
  return () => {
    window.removeEventListener("error", logWindowError);
    window.removeEventListener("unhandledrejection", logWindowError);
  };
}
