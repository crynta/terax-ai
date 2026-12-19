import {
  getLeafBlockMode,
  leafProgramScroll,
  leafRevision,
  leafScreen,
  leafStyledScreen,
} from "@/modules/terminal/lib/terminalSessionApi";
import { invoke } from "@tauri-apps/api/core";
import {
  type AgentBrief,
  buildDash,
  parseShellList,
  type Timeline,
  type TrackedSession,
} from "./lib/dash";
import { type PhoneDecision, visibleDecisions } from "./lib/decisions";
import {
  type MobileLauncher,
  MobileRequestError,
  type MobileSpace,
  type MobileTerminal,
  screenHash,
} from "./lib/protocol";
import { parseWatch, versionOf, type WatchRequest } from "./lib/watch";

export type WatchContext = {
  list(): {
    terminals: MobileTerminal[];
    spaces: MobileSpace[];
    launchers: readonly MobileLauncher[];
  };
  decisions(): readonly PhoneDecision[];
  agentKey(agent: string): string;
  warmTab(tabId: number): void;
  /** The phone looked at these panes' agents: the shown terminal and cards it checked. */
  seen?(leaves: number[]): void;
  /**
   * Changes when the theme does (the screen part carries its colours). Reading the colours
   * themselves costs a style resolution per token, too much for every tick.
   */
  themeKey?(): string;
  /** What the agent dashboard reads; without it a dashboard watch gets no dash part. */
  dash?: {
    sessions(): Readonly<Record<number, TrackedSession>>;
    timeline(): Timeline;
    labelAgent(agent: string): string;
  };
};

const TICK_MS = 100;
const CHAT_EVERY_MS = 1000;
// One page holds one watch; a few phones with a spare each.
const MAX_WAITERS = 8;
// A page renews its watch at once, so a watcher silent this long is gone (reloaded or closed).
const WATCHER_IDLE_MS = 60_000;
// A transcript changes on every token, so a working agent's brief is read at most this often.
const BRIEF_WORKING_MS = 3000;
const BRIEF_IDLE_MS = 15_000;
// Enough of an asking agent's screen for its question and every option.
const PROMPT_LINES = 60;
// Agents whose transcript Terax reads.
const BRIEF_AGENTS: ReadonlySet<string> = new Set(["claude", "codex"]);

type BriefEntry = {
  version: string | null;
  brief: AgentBrief | null;
  checkedAt: number;
  busy: boolean;
};

type ScreenPart = { version: string } & Record<string, unknown>;

type ChatPart = { version: string } & Record<string, unknown>;

/**
 * What one page's watches share: when its chat was last read, and a chat read whose answer has
 * not reached the page yet. A watch finished by a screen change before the read resolved leaves
 * it here for the next watch, so a busy screen never starves the chat.
 */
type WatcherState = {
  chatCheckedAt: number;
  chatBusy: boolean;
  chat: { leaf: number; part: ChatPart } | null;
  usedAt: number;
};

/** The text a phone shows, with the visible lines in their real colours. */
function stringList(value: unknown): string[] {
  return Array.isArray(value)
    ? value.filter((item): item is string => typeof item === "string")
    : [];
}

function readScreen(terminal: MobileTerminal, lines: number): ScreenPart {
  const styled = leafStyledScreen(terminal.leaf, lines);
  if (!styled) return { version: "starting", starting: true };
  const colours = { fg: styled.foreground, bg: styled.background };
  // A full-screen program keeps no scrollback; the phone scrolls it with wheel steps.
  const scroll = leafProgramScroll(terminal.leaf);
  // At a block prompt typed text belongs to Terax's command editor, so the phone sends whole lines.
  const prompt = getLeafBlockMode(terminal.leaf) === "prompt";
  const extra = {
    ...(scroll ? { scroll } : {}),
    ...(prompt ? { prompt } : {}),
  };
  const modes = `${scroll}${prompt ? ",prompt" : ""}`;
  if (styled.screen) {
    const screen = styled.screen;
    const styles = screen.styles.map((style) => [
      style.fg,
      style.bg,
      style.flags,
    ]);
    return {
      version: screenHash(
        `${screen.text}\u0000${screen.from},${screen.blank}${JSON.stringify(screen.lines)}${JSON.stringify(styles)}${colours.fg},${colours.bg}${modes}`,
        styled.cols,
      ),
      text: screen.text,
      cols: styled.cols,
      from: screen.from,
      blank: screen.blank,
      lines: screen.lines,
      styles,
      ...colours,
      ...extra,
    };
  }
  const plain = leafScreen(terminal.leaf, lines);
  if (!plain) return { version: "starting", starting: true };
  return {
    version: screenHash(
      `${plain.text}\u0000${colours.fg},${colours.bg}${modes}`,
      plain.cols,
    ),
    text: plain.text,
    cols: plain.cols,
    ...colours,
    ...extra,
  };
}

/**
 * Answers phones' `watch` requests: each waits until something it shows
 * changed (the terminal list, open permission requests, the watched
 * terminal's screen or its agent's chat) or until its time is up. Nothing
 * runs while no phone waits.
 */
export function createWatchServer(ctx: WatchContext) {
  const waiters = new Map<string, () => void>();
  // Per page, so a streaming agent costs one chat read a second.
  const watchers = new Map<string, WatcherState>();
  // Shared by every phone: one transcript read and one screen read per pane.
  const briefs = new Map<number, BriefEntry>();
  const prompts = new Map<number, { revision: number | null; text: string }>();
  let disposed = false;

  function refreshBrief(terminal: MobileTerminal, onChange: () => void) {
    const now = Date.now();
    const entry = briefs.get(terminal.leaf) ?? {
      version: null,
      brief: null,
      checkedAt: 0,
      busy: false,
    };
    briefs.set(terminal.leaf, entry);
    const every =
      terminal.agentStatus === "working" ? BRIEF_WORKING_MS : BRIEF_IDLE_MS;
    if (entry.busy || now - entry.checkedAt < every) return;
    entry.busy = true;
    entry.checkedAt = now;
    invoke<Record<string, unknown>>("agent_brief", {
      pane: terminal.leaf,
      since: entry.version,
    })
      .then((reply) => {
        if (reply.unchanged === true) return;
        if (reply.available !== true) {
          entry.version = null;
          entry.brief = null;
        } else {
          entry.version =
            typeof reply.version === "string" ? reply.version : null;
          entry.brief = {
            files: typeof reply.files === "number" ? reply.files : 0,
            activity:
              typeof reply.activity === "string" ? reply.activity : null,
            last: typeof reply.last === "string" ? reply.last : null,
            subagents:
              typeof reply.subagents === "number" ? reply.subagents : 0,
            subagentNames: stringList(reply.subagentNames),
            backgroundAgents:
              typeof reply.backgroundAgents === "number"
                ? reply.backgroundAgents
                : 0,
            backgroundAgentNames: stringList(reply.backgroundAgentNames),
            shells: typeof reply.shells === "number" ? reply.shells : 0,
            shellList: parseShellList(reply.shellList),
          };
        }
        onChange();
      })
      .catch(() => {
        // Forget the version too, or the next read answers `unchanged` and the brief stays empty.
        entry.version = null;
        entry.brief = null;
      })
      .finally(() => {
        entry.busy = false;
      });
  }

  function readPrompt(terminal: MobileTerminal): string | null {
    const revision = leafRevision(terminal.leaf);
    const cached = prompts.get(terminal.leaf);
    if (cached && revision !== null && cached.revision === revision) {
      return cached.text;
    }
    const screen = leafScreen(terminal.leaf, PROMPT_LINES);
    if (!screen) return null;
    prompts.set(terminal.leaf, { revision, text: screen.text });
    return screen.text;
  }

  function dashFor(
    terminals: readonly MobileTerminal[],
    decided: ReadonlySet<number>,
    onChange: () => void,
  ) {
    const dash = ctx.dash;
    if (!dash) return null;
    const live = new Set<number>();
    const texts = new Map<number, string>();
    for (const terminal of terminals) {
      if (!terminal.agentStatus || terminal.cold) continue;
      live.add(terminal.leaf);
      if (terminal.agentKey && BRIEF_AGENTS.has(terminal.agentKey)) {
        refreshBrief(terminal, onChange);
      }
      if (terminal.agentStatus === "waiting" && !decided.has(terminal.leaf)) {
        const text = readPrompt(terminal);
        if (text !== null) texts.set(terminal.leaf, text);
      }
    }
    for (const leaf of briefs.keys()) if (!live.has(leaf)) briefs.delete(leaf);
    for (const leaf of prompts.keys()) {
      if (!texts.has(leaf)) prompts.delete(leaf);
    }
    const known = new Map<number, AgentBrief>();
    for (const [leaf, entry] of briefs) {
      if (entry.brief) known.set(leaf, entry.brief);
    }
    return buildDash(
      terminals,
      dash.sessions(),
      dash.timeline(),
      known,
      texts,
      Date.now(),
      ctx.agentKey,
      dash.labelAgent,
    );
  }

  function decisionsFor(terminals: readonly MobileTerminal[]) {
    const leaves = new Set(terminals.map((terminal) => terminal.leaf));
    return visibleDecisions(ctx.decisions(), leaves).map((decision) => ({
      id: decision.id,
      leaf: decision.leaf,
      agent: ctx.agentKey(decision.agent),
      tool: decision.tool,
      preview: decision.preview,
      suggestions: decision.suggestions,
    }));
  }

  function watcherState(watcher: string): WatcherState {
    let state = watchers.get(watcher);
    if (!state) {
      state = { chatCheckedAt: 0, chatBusy: false, chat: null, usedAt: 0 };
      watchers.set(watcher, state);
    }
    state.usedAt = Date.now();
    return state;
  }

  /** Drops the state of pages that stopped watching; watcher ids are random per page load. */
  function pruneWatchers(now: number) {
    for (const [watcher, state] of watchers) {
      if (!waiters.has(watcher) && now - state.usedAt > WATCHER_IDLE_MS) {
        watchers.delete(watcher);
      }
    }
  }

  function wait(request: WatchRequest): Promise<unknown> {
    return new Promise((resolve) => {
      let done = false;
      let timer: ReturnType<typeof setTimeout> | undefined;
      let screenKey: string | undefined;
      let screen: ScreenPart | null = null;
      const phone = watcherState(request.watcher);
      const deadline = Date.now() + request.wait;

      const finish = (value: unknown) => {
        if (done) return;
        done = true;
        clearTimeout(timer);
        phone.usedAt = Date.now();
        if (waiters.get(request.watcher) === cancel) {
          waiters.delete(request.watcher);
        }
        resolve(value);
      };
      const cancel = () => finish({ unchanged: true });
      waiters.set(request.watcher, cancel);

      const wake = () => {
        if (done) return;
        clearTimeout(timer);
        check();
      };

      const checkChat = (terminal: MobileTerminal) => {
        if (
          phone.chatBusy ||
          Date.now() - phone.chatCheckedAt < CHAT_EVERY_MS
        ) {
          return;
        }
        phone.chatBusy = true;
        phone.chatCheckedAt = Date.now();
        const leaf = terminal.leaf;
        invoke<Record<string, unknown>>("agent_chat", {
          pane: leaf,
          since: request.since.chat,
        })
          .then((chat) => {
            if (chat.unchanged === true) {
              // The page has the current chat, so anything held back is older.
              if (phone.chat?.leaf === leaf) phone.chat = null;
              return;
            }
            const version =
              chat.available === true && typeof chat.version === "string"
                ? chat.version
                : "none";
            phone.chat = { leaf, part: { ...chat, version } };
            wake();
          })
          .catch(() => {
            phone.chat = {
              leaf,
              part: { available: false, version: "none" },
            };
            wake();
          })
          .finally(() => {
            phone.chatBusy = false;
          });
      };

      const check = () => {
        if (done) return;
        const list = ctx.list();
        const shown =
          request.leaf === null
            ? undefined
            : list.terminals.find((item) => item.leaf === request.leaf);
        const reply: Record<string, unknown> = {};
        if (request.view === "chat" && shown) {
          checkChat(shown);
          const held = phone.chat;
          if (held && held.leaf === shown.leaf) {
            if (held.part.version === request.since.chat) phone.chat = null;
            else reply.chat = held.part;
          }
        }
        const listVersion = versionOf(list);
        if (listVersion !== request.since.list) {
          reply.list = { version: listVersion, ...list };
        }
        const decisions = decisionsFor(list.terminals);
        const decisionsVersion = versionOf(decisions);
        if (decisionsVersion !== request.since.decisions) {
          reply.decisions = { version: decisionsVersion, items: decisions };
        }
        if (request.dash) {
          const decided = new Set(decisions.map((item) => item.leaf));
          const dash = dashFor(list.terminals, decided, wake);
          if (dash) {
            const dashVersion = versionOf(dash);
            if (dashVersion !== request.since.dash) {
              reply.dash = { version: dashVersion, ...dash };
            }
          }
        }
        const terminal = shown;
        // The chat view keeps the screen too: its questions become answer buttons.
        if (request.leaf !== null) {
          let part: ScreenPart;
          if (!terminal) {
            part = { version: "gone", gone: true };
          } else if (terminal.cold) {
            ctx.warmTab(terminal.tab);
            part = { version: "starting", starting: true };
          } else {
            const key = screenKeyOf(terminal.leaf);
            // The screen is read again only once the terminal, its theme or its scroll route changed.
            if (!screen || key === null || key !== screenKey) {
              screen = readScreen(terminal, request.lines);
              screenKey = key ?? undefined;
            }
            part = screen;
          }
          if (part.version !== request.since.screen) reply.screen = part;
        }
        if (Object.keys(reply).length > 0) {
          finish(reply);
          return;
        }
        if (Date.now() >= deadline) {
          finish({ unchanged: true });
          return;
        }
        timer = setTimeout(check, Math.min(TICK_MS, deadline - Date.now()));
      };
      check();
    });
  }

  /** Everything a screen part depends on; null when the terminal cannot say. */
  function screenKeyOf(leaf: number): string | null {
    const revision = leafRevision(leaf);
    if (revision === null) return null;
    return `${revision}\u0000${leafProgramScroll(leaf) ?? ""}\u0000${ctx.themeKey?.() ?? ""}`;
  }

  /** Answers every waiting phone and forgets what pages had. */
  function reset(): void {
    for (const cancel of [...waiters.values()]) cancel();
    watchers.clear();
    briefs.clear();
    prompts.clear();
  }

  return {
    watch(params: unknown): Promise<unknown> {
      if (disposed) throw new MobileRequestError("Terax is reloading");
      const request = parseWatch(params);
      if (ctx.seen) {
        // Only panes the phone may see, so a private tab is never touched.
        const listed = new Set(
          ctx.list().terminals.map((terminal) => terminal.leaf),
        );
        const seen = [
          ...request.seen,
          ...(request.leaf === null ? [] : [request.leaf]),
        ].filter((leaf) => listed.has(leaf));
        if (seen.length > 0) ctx.seen(seen);
      }
      waiters.get(request.watcher)?.();
      pruneWatchers(Date.now());
      if (waiters.size >= MAX_WAITERS) {
        throw new MobileRequestError("too many phones are waiting");
      }
      return wait(request);
    },
    /** Phone access stopped: nothing may keep reading for phones that are gone. */
    reset,
    dispose(): void {
      disposed = true;
      reset();
    },
  };
}
