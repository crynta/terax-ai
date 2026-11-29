let adaptedCore: typeof import("./GhosttyCoreRuntime") | undefined;

export async function loadAdaptedCore() {
  adaptedCore ??= await import("./GhosttyCoreRuntime");
  return adaptedCore.prepareAdaptedSession();
}

export function adaptedCoreDiagnostics() {
  return adaptedCore?.ghosttyCoreRuntimeDiagnostics() ?? null;
}

if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    adaptedCore = undefined;
  });
}
