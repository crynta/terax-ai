import { MAX_SCREEN_LINES, MobileRequestError, screenHash } from "./protocol";

/** Longest a phone's `watch` may wait; the native side caps it the same way. */
export const MAX_WATCH_MS = 25_000;
const MAX_WATCHER_CHARS = 64;

export type WatchView = "terminal" | "chat";

/** What the phone already has, by version; null asks for it. */
export type WatchSince = {
  screen: string | null;
  list: string | null;
  chat: string | null;
  decisions: string | null;
  dash: string | null;
};

/**
 * A phone waiting for the next change: `{ watcher, leaf, lines, view, since,
 * wait, dash, seen }`. A newer watch from the same watcher (one page) replaces an older one.
 */
export type WatchRequest = {
  watcher: string;
  leaf: number | null;
  lines: number;
  view: WatchView;
  since: WatchSince;
  wait: number;
  /** The agent dashboard is on screen: send its part too. */
  dash: boolean;
  /** Finished agents checked on the phone since its last watch, by pane. */
  seen: number[];
};

const MAX_SEEN = 32;

function record(value: unknown): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new MobileRequestError("parameters must be an object");
  }
  return value as Record<string, unknown>;
}

function version(value: unknown): string | null {
  return typeof value === "string" && value.length <= 128 ? value : null;
}

export function parseWatch(params: unknown): WatchRequest {
  const value = record(params);
  const watcher = value.watcher;
  if (
    typeof watcher !== "string" ||
    watcher.length === 0 ||
    watcher.length > MAX_WATCHER_CHARS ||
    !/^[A-Za-z0-9-]+$/.test(watcher)
  ) {
    throw new MobileRequestError("watcher id is required");
  }
  const leaf =
    typeof value.leaf === "number" && Number.isSafeInteger(value.leaf)
      ? value.leaf
      : null;
  const lines = Number.isSafeInteger(value.lines)
    ? Math.min(Math.max(value.lines as number, 1), MAX_SCREEN_LINES)
    : 200;
  const wait = Number.isFinite(value.wait)
    ? Math.min(Math.max(Math.floor(value.wait as number), 0), MAX_WATCH_MS)
    : 0;
  const since =
    typeof value.since === "object" && value.since !== null
      ? (value.since as Record<string, unknown>)
      : {};
  return {
    watcher,
    leaf,
    lines,
    view: value.view === "chat" ? "chat" : "terminal",
    since: {
      screen: version(since.screen),
      list: version(since.list),
      chat: version(since.chat),
      decisions: version(since.decisions),
      dash: version(since.dash),
    },
    wait,
    dash: value.dash === true,
    seen: Array.isArray(value.seen)
      ? value.seen
          .filter(
            (leaf): leaf is number =>
              typeof leaf === "number" && Number.isSafeInteger(leaf),
          )
          .slice(0, MAX_SEEN)
      : [],
  };
}

/** A version for any JSON-able value; only detects change. */
export function versionOf(value: unknown): string {
  return screenHash(JSON.stringify(value) ?? "", 0);
}
