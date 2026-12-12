// Load the name maps on demand. Each <img> then fetches only its resolved SVG.
import type { IconEngine } from "./iconEngine";

let engine: IconEngine | null = null;
let loading: Promise<void> | null = null;
const listeners = new Set<() => void>();

/** Starts (once) loading the icon name maps. Resolves when icons are synchronous. */
export function preloadFileIcons(): Promise<void> {
  if (engine) return Promise.resolve();
  loading ??= import("./iconEngine").then(
    (mod) => {
      engine = mod.iconEngine;
      loading = null;
      for (const listener of [...listeners]) listener();
    },
    (error: unknown) => {
      // Allow a retry on the next demand instead of caching the failure.
      loading = null;
      console.warn("[terax] file icons failed to load:", error);
    },
  );
  return loading;
}

/**
 * Resolve icons after mounting. Once the name maps load, lookups are
 * synchronous and late subscribers no longer need a listener slot.
 */
export function subscribeFileIcons(listener: () => void): () => void {
  if (engine) return noop;
  listeners.add(listener);
  void preloadFileIcons();
  return () => {
    listeners.delete(listener);
  };
}

function noop(): void {}

/** Pure read of the current icon URL: "" until the name maps have loaded. */
export function peekFileIconUrl(name: string): string {
  return engine ? engine.fileIconUrl(name) : "";
}

export function peekFolderIconUrl(name: string, expanded: boolean): string {
  return engine ? engine.folderIconUrl(name, expanded) : "";
}
