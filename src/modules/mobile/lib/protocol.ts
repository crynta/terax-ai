import type { Tab } from "@/modules/tabs/lib/useTabs";
import { leafIds } from "@/modules/terminal/lib/panes";

export const MAX_SCREEN_LINES = 1000;
export const MAX_SEND_CHARS = 16_000;

/** working: busy. waiting: asking you something. done: finished its turn, at its prompt. */
export type MobileAgent = {
  agent: string;
  status: "working" | "waiting" | "done";
};

export type MobileSpace = { id: string; name: string };

export type MobileLauncher = { id: string; label: string };

/** What the phone may start: a shell, or one of the agent launchers. */
export type MobileOpen = { spaceId: string; launcher: string | null };

export type MobileTerminal = {
  leaf: number;
  tab: number;
  spaceId: string;
  space: string;
  cold: boolean;
  title: string;
  active: boolean;
  agent: string | null;
  agentStatus: MobileAgent["status"] | null;
};

export class MobileRequestError extends Error {}

/**
 * Terax marks an agent "waiting" both when it asks something and when it only
 * finished its turn. The phone shows the second as done, so only a real
 * question reads as needing you.
 */
export function phoneStatus(
  status: "working" | "waiting",
  askedLast: boolean,
): MobileAgent["status"] {
  if (status === "working") return "working";
  return askedLast ? "waiting" : "done";
}

const KEYS: Record<string, string> = {
  enter: "\r",
  esc: "\x1b",
  tab: "\t",
  "shift-tab": "\x1b[Z",
  up: "\x1b[A",
  down: "\x1b[B",
  right: "\x1b[C",
  left: "\x1b[D",
  backspace: "\x7f",
  "ctrl-c": "\x03",
  "ctrl-d": "\x04",
};

/** Private tabs never leave the machine, matching the AI context rule. */
export function describeTerminals(
  tabs: Tab[],
  activeTabId: number,
  agents: Record<number, MobileAgent>,
  labelAgent: (agent: string) => string,
  spaces: readonly MobileSpace[],
): MobileTerminal[] {
  const order = new Map(spaces.map((space, index) => [space.id, index]));
  const names = new Map(spaces.map((space) => [space.id, space.name]));
  return tabs
    .filter((tab) => tab.kind === "terminal" && !tab.private)
    .map((tab, index) => ({ tab, index }))
    .sort(
      (a, b) =>
        (order.get(a.tab.spaceId) ?? spaces.length) -
          (order.get(b.tab.spaceId) ?? spaces.length) || a.index - b.index,
    )
    .flatMap(({ tab }) => {
      if (tab.kind !== "terminal") return [];
      const leaves = leafIds(tab.paneTree);
      return leaves.map((leaf, index) => {
        const agent = agents[leaf];
        return {
          leaf,
          tab: tab.id,
          spaceId: tab.spaceId,
          space: names.get(tab.spaceId) ?? "Default",
          cold: tab.cold === true,
          title: leaves.length > 1 ? `${tab.title} ${index + 1}` : tab.title,
          active: tab.id === activeTabId && tab.activeLeafId === leaf,
          agent: agent ? labelAgent(agent.agent) : null,
          agentStatus: agent?.status ?? null,
        };
      });
    });
}

/** Panes of private tabs, sorted, so an unchanged set compares equal. */
export function privateLeafIds(tabs: readonly Tab[]): number[] {
  return tabs
    .flatMap((tab) =>
      tab.kind === "terminal" && tab.private ? leafIds(tab.paneTree) : [],
    )
    .sort((a, b) => a - b);
}

function record(params: unknown): Record<string, unknown> {
  if (typeof params !== "object" || params === null || Array.isArray(params)) {
    throw new MobileRequestError("parameters must be an object");
  }
  return params as Record<string, unknown>;
}

export function requireTerminal(
  params: unknown,
  allowed: readonly MobileTerminal[],
): MobileTerminal {
  const leaf = record(params).leaf;
  const terminal = Number.isSafeInteger(leaf)
    ? allowed.find((t) => t.leaf === leaf)
    : undefined;
  if (!terminal) throw new MobileRequestError("terminal is not available");
  return terminal;
}

export function parseScreen(params: unknown): {
  lines: number;
  since: string | null;
} {
  const value = record(params);
  const lines = Number.isSafeInteger(value.lines)
    ? Math.min(Math.max(value.lines as number, 1), MAX_SCREEN_LINES)
    : 200;
  const since = typeof value.since === "string" ? value.since : null;
  return { lines, since };
}

export function parseSend(params: unknown): { text: string; enter: boolean } {
  const value = record(params);
  if (typeof value.text !== "string") {
    throw new MobileRequestError("text is required");
  }
  if (value.text.length > MAX_SEND_CHARS) {
    throw new MobileRequestError("text is too long");
  }
  return { text: value.text, enter: value.enter === true };
}

export function keySequence(params: unknown): string {
  const key = record(params).key;
  const sequence =
    typeof key === "string" && Object.prototype.hasOwnProperty.call(KEYS, key)
      ? KEYS[key]
      : undefined;
  if (sequence === undefined) {
    throw new MobileRequestError("unsupported key");
  }
  return sequence;
}

/**
 * A new terminal from the phone: an existing space, and either a plain shell
 * or a launcher by id. The command itself always comes from the desktop's
 * preferences, never from the phone.
 */
export function parseOpen(
  params: unknown,
  spaces: readonly MobileSpace[],
  launchers: readonly MobileLauncher[],
): MobileOpen {
  const value = record(params);
  const space = spaces.find((s) => s.id === value.space);
  if (!space) throw new MobileRequestError("space is not available");
  if (value.launcher === null || value.launcher === undefined) {
    return { spaceId: space.id, launcher: null };
  }
  const launcher = launchers.find((l) => l.id === value.launcher);
  if (!launcher) throw new MobileRequestError("unknown agent");
  return { spaceId: space.id, launcher: launcher.id };
}

/**
 * Why a terminal cannot be closed from the phone, or null when it can. Terax
 * keeps one tab in every space, so the last tab's last pane stays open.
 */
export function closeRefusal(
  tabs: readonly Tab[],
  leaf: number,
): string | null {
  const tab = tabs.find(
    (t) => t.kind === "terminal" && leafIds(t.paneTree).includes(leaf),
  );
  if (tab?.kind !== "terminal") return "terminal is not available";
  if (leafIds(tab.paneTree).length > 1) return null;
  const others = tabs.some((t) => t.id !== tab.id && t.spaceId === tab.spaceId);
  return others
    ? null
    : "This is the last tab in its space, so Terax keeps it open.";
}

/** FNV-1a over UTF-16 code units; only detects change, not tampering. */
export function screenHash(text: string, cols: number): string {
  let hash = 0x811c9dc5 ^ cols;
  for (let i = 0; i < text.length; i++) {
    hash ^= text.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return `${(hash >>> 0).toString(36)}-${text.length}`;
}
