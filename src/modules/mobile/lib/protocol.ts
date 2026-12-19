import type { Tab } from "@/modules/tabs/lib/useTabs";
import { findLeafCwd, leafIds } from "@/modules/terminal/lib/panes";
import { type PaneBox, paneLayout } from "./paneLayout";

export const MAX_SCREEN_LINES = 3000;
export const MAX_SEND_CHARS = 16_000;
/** Wheel steps one `scroll` request may carry, as one desktop wheel event at most. */
export const MAX_SCROLL_STEPS = 10;

/** working: busy. waiting: asking you something. done: finished its turn, at its prompt. */
export type MobileAgent = {
  agent: string;
  /** `done` is a finished turn nobody has looked at yet, `idle` one that was seen. */
  status: "working" | "waiting" | "done" | "idle";
};

export type MobileSpace = { id: string; name: string };

export type MobileLauncher = { id: string; label: string };

/**
 * What the phone may start: a shell, or one of the agent launchers, in the space's folder or,
 * with `from`, in the folder of that listed terminal.
 */
export type MobileOpen = {
  spaceId: string;
  launcher: string | null;
  from: number | null;
};

export type MobileTerminal = {
  leaf: number;
  tab: number;
  spaceId: string;
  space: string;
  cold: boolean;
  title: string;
  active: boolean;
  agent: string | null;
  /** The agent's icon key on the phone (`claude`, `codex`, ...). */
  agentKey: string | null;
  agentStatus: MobileAgent["status"] | null;
  /**
   * The folder the pane works in, by name only (the pane's folder, else the tab's), so the phone
   * groups agents by project as MenuTools does, not by space. Absent while the folder is unknown.
   */
  project?: string;
  /** Only for a pane of a split tab: its place in the tab, so the phone can group and draw it. */
  pane?: PaneBox;
  tabTitle?: string;
};

export class MobileRequestError extends Error {
  /** Part of the request already reached the terminal: Terax never runs it again as a retry. */
  partial = false;
}

export type MobileReply = {
  ok: boolean;
  result?: unknown;
  error?: string;
  partial?: boolean;
};

/** The window's answer to a request that threw; only its own refusals are worded for the phone. */
export function failedReply(error: unknown): MobileReply {
  if (!(error instanceof MobileRequestError)) {
    console.error("[terax] phone request failed:", error);
    return { ok: false, error: "request failed" };
  }
  return { ok: false, error: error.message, partial: error.partial };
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
  "1": "1",
  "2": "2",
  "3": "3",
  "4": "4",
  "5": "5",
  "6": "6",
  "7": "7",
  "8": "8",
  "9": "9",
};

/** The last part of a folder path, either separator; "" for none or a root. */
export function folderName(path: string | undefined): string {
  return (path ?? "").split(/[\\/]/).filter(Boolean).pop() ?? "";
}

/** Private tabs never leave the machine, matching the AI context rule. */
export function describeTerminals(
  tabs: Tab[],
  activeTabId: number,
  agents: Record<number, MobileAgent>,
  labelAgent: (agent: string) => string,
  spaces: readonly MobileSpace[],
  keyAgent: (agent: string) => string = () => "agent",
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
      const boxes = leaves.length > 1 ? paneLayout(tab.paneTree) : null;
      return leaves.map((leaf, index): MobileTerminal => {
        const agent = agents[leaf];
        const pane = boxes?.get(leaf);
        const project = folderName(findLeafCwd(tab.paneTree, leaf) ?? tab.cwd);
        return {
          leaf,
          tab: tab.id,
          spaceId: tab.spaceId,
          space: names.get(tab.spaceId) ?? "Default",
          cold: tab.cold === true,
          title: leaves.length > 1 ? `${tab.title} ${index + 1}` : tab.title,
          active: tab.id === activeTabId && tab.activeLeafId === leaf,
          agent: agent ? labelAgent(agent.agent) : null,
          agentKey: agent ? keyAgent(agent.agent) || "agent" : null,
          agentStatus: agent?.status ?? null,
          ...(project ? { project } : {}),
          ...(pane ? { pane, tabTitle: tab.title } : {}),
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

/** Wheel steps for a full-screen program: a nonzero integer, positive toward newer output. */
export function parseScroll(params: unknown): number {
  const steps = record(params).steps;
  if (
    !Number.isSafeInteger(steps) ||
    steps === 0 ||
    Math.abs(steps as number) > MAX_SCROLL_STEPS
  ) {
    throw new MobileRequestError("unsupported scroll");
  }
  return steps as number;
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
  terminals: readonly MobileTerminal[] = [],
): MobileOpen {
  const value = record(params);
  const space = spaces.find((s) => s.id === value.space);
  if (!space) throw new MobileRequestError("space is not available");
  let from: number | null = null;
  if (value.from !== null && value.from !== undefined) {
    from = requireTerminal({ leaf: value.from }, terminals).leaf;
  }
  if (value.launcher === null || value.launcher === undefined) {
    return { spaceId: space.id, launcher: null, from };
  }
  const launcher = launchers.find((l) => l.id === value.launcher);
  if (!launcher) throw new MobileRequestError("unknown agent");
  return { spaceId: space.id, launcher: launcher.id, from };
}

/**
 * The folder a terminal opened `from` another one starts in: where that pane's shell is now
 * (`live`, from OSC 7), else the folder its pane or tab last reported. Its tab must still be a
 * listed terminal tab in the same kind of workspace as the new one, since a WSL or remote path
 * means nothing to a local shell.
 */
export function openFromCwd(
  tabs: readonly Tab[],
  from: number,
  spaceId: string,
  live: (leaf: number) => string | null,
  sameEnv: (a: string, b: string) => boolean,
): string {
  const tab = tabs.find(
    (t) =>
      t.kind === "terminal" && !t.private && leafIds(t.paneTree).includes(from),
  );
  if (tab?.kind !== "terminal") {
    throw new MobileRequestError("terminal is not available");
  }
  if (tab.spaceId !== spaceId && !sameEnv(tab.spaceId, spaceId)) {
    throw new MobileRequestError(
      "That terminal is in another kind of workspace; open the terminal in its own space.",
    );
  }
  const cwd = live(from) ?? findLeafCwd(tab.paneTree, from) ?? tab.cwd;
  if (!cwd) {
    throw new MobileRequestError(
      "Terax does not know that terminal's folder yet.",
    );
  }
  return cwd;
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
