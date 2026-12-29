import type {
  AgentEntity_Serialize,
  OrchAgent_Serialize,
  OrchPrompt_Serialize,
  PendingPermission_Serialize,
  Tab_Serialize,
  WorktreeEntry_Serialize,
} from "@/core/commands";
import { shortAgent } from "./format";
import { type Context, effortName, modelName } from "./usage";
import type { FoundPane, FoundProject, FoundSession } from "./foundSessions";

export type Agents = Readonly<Record<string, OrchAgent_Serialize>>;
export type Terminals = Readonly<Record<string, AgentEntity_Serialize>>;
export type Prompts = Readonly<Record<string, OrchPrompt_Serialize>>;

export type Sources = {
  agents: Agents;
  terminals: Terminals;
  /** Tabs of the space on screen, for names the person gave them. */
  tabs?: readonly Tab_Serialize[];
  activeTabId?: number | null;
  /** Sessions Terax did not start, and saved ones. */
  found?: Readonly<Record<string, FoundSession>>;
  /** What the engine knows about projects. It decides what belongs together. */
  projects?: readonly FoundProject[];
  chatsMore?: number;
  panes?: readonly FoundPane[];
  agentProjects?: Readonly<Record<string, string>>;
  /** Rows with a New line in For you. */
  fresh?: ReadonlySet<string>;
  worktrees?: readonly Pick<
    WorktreeEntry_Serialize,
    "path" | "branch" | "isMain"
  >[];
};

type Mark = "needs" | "working" | "failed" | "unread" | "stale" | "";

export type AgentItem = {
  agent: string;
  liveProcessCount?: number;
  actionKey?: string;
  name: string;
  /** The whole title, when `name` is shorter. */
  title?: string;
  /** Nobody has named it yet. */
  untitled?: boolean;
  /** Terax cannot tell which session this is. */
  unsure?: boolean;
  mark: Mark;
  /** The state in words, for the tooltip and the spoken label. */
  state: string;
  since: number | null;
  startedAt: number;
  /** When it last did something, unless it works now. */
  activeAt?: number;
  /** The branch, or the worktree when it has none. */
  where?: string | null;
  /** The linked worktree it works in. The main checkout is none. */
  worktree?: string | null;
  /** The app it runs in, when that is not Terax. */
  place?: string;
  saved?: boolean;
  /** Terax has no connection to it, whether it had finished or not. */
  offline?: boolean;
  action?: FoundSession["action"];
  unavailable?: FoundSession["unavailable"];
  model?: string;
  effort?: string;
  /** Asked for at the start. The agent has not said what it runs. */
  requested?: boolean;
  context?: Context | null;
  path?: string | null;
  /** The root of its project, empty when there is none. */
  project?: string;
  parent?: string | null;
  /** What it does now, or why it failed. */
  news?: string | null;
  trustRequired?: boolean;
  result?: string | null;
  /** Nothing more happens here unless the person acts. */
  finished: boolean;
  ended?: boolean;
};

export type AgentNode = {
  key: string;
  hit?: boolean;
  /** Finished under a lead, so it belongs in the "3 finished" line. */
  folded: boolean;
  /** Agents started by Terax in this branch that have not ended. */
  live: number;
  kids: AgentNode[];
};

export type AgentAsk = {
  id: string;
  agent: string;
  at: number;
  prompt?: OrchPrompt_Serialize;
  permission?: PendingPermission_Serialize;
};

export const folder = (path?: string | null) =>
  path?.split(/[\\/]/).filter(Boolean).at(-1);

const rank = (state: string, reason?: string | null) =>
  state === "waiting" || (state.startsWith("needs") && reason !== "idle")
    ? 0
    : state === "working"
      ? 1
      : 2;
const terminalRank = (t: AgentEntity_Serialize) =>
  rank(t.session?.state ?? "", t.session?.waitingReason);

const ended = (phase: string) => /stopped|failed|lost/.test(phase);
const words = (state: string) =>
  state.replace(/[A-Z]/g, " $&").replace("-", " ").toLowerCase();

/** Pane ids are reused after a restart, so only a live record can claim one. */
function ownPane(agent?: OrchAgent_Serialize) {
  return agent?.surface.kind === "pane" &&
    agent.observed.kind === "live" &&
    !ended(agent.phase)
    ? agent.surface
    : undefined;
}

/** The terminal a row opens. Sub-agents inside a terminal open that terminal. */
export function paneOf(key: string, { agents, terminals }: Sources) {
  const pane = agents[key]
    ? ownPane(agents[key])
    : terminals[key.split("/")[0]];
  return pane?.tabId != null && pane.leafId != null
    ? { tabId: pane.tabId, leafId: pane.leafId }
    : undefined;
}

export function activePane(from: Sources) {
  const tab = from.tabs?.find(({ id }) => id === from.activeTabId);
  const leaf = tab?.kind === "terminal" ? tab.activeLeafId : undefined;
  return (key: string) => {
    const pane = paneOf(key, from);
    return (
      pane &&
      pane.tabId === from.activeTabId &&
      (leaf == null || pane.leafId === leaf)
    );
  };
}

const places: Record<FoundSession["place"], string> = {
  terminal: "Terminal",
  claudeApp: "Claude app",
  codexApp: "Codex app",
  background: "Background",
  unknown: "",
};

const slashes = (path: string) => `${path.replaceAll("\\", "/")}/`;
const inside = (path: string, root: string) =>
  slashes(path).startsWith(slashes(root));

function checkout(path: string | null | undefined, { worktrees }: Sources) {
  return (
    path &&
    worktrees
      ?.filter((tree) => inside(path, tree.path))
      .sort((a, b) => b.path.length - a.path.length)[0]
  );
}

function where(
  path: string | null | undefined,
  from: Sources,
  also?: FoundSession,
) {
  if (also?.presence === "saved") return also.branch ?? also.worktree;
  const tree = checkout(path, from);
  return (
    also?.branch ?? (tree ? (tree.branch ?? folder(tree.path)) : also?.worktree)
  );
}

function linked(path: string | null | undefined, from: Sources) {
  const tree = checkout(path, from);
  return tree && !tree.isMain ? folder(tree.path) : undefined;
}

/**
 * The project of a folder, when nothing better says it. A folder that holds
 * other projects, like the home folder, speaks only for itself.
 */
export function projectAt(path: string | null | undefined, from: Sources) {
  if (!path) return;
  const { projects = [], worktrees = [] } = from;
  const root = projects
    .map((project) => project.root)
    .filter(
      (root) =>
        inside(path, root) &&
        (inside(root, path) ||
          !projects.some(
            (other) => other.root !== root && inside(other.root, root),
          )),
    )
    .sort((a, b) => b.length - a.length)[0];
  if (root) return root;
  return checkout(path, from)
    ? worktrees.find((tree) => tree.isMain)?.path
    : undefined;
}

/** Long titles are often prompts, and a path in them hides the part that differs. */
const short = (title: string) =>
  title.replace(
    /(^|[^\w:/\\.])((?:~|[A-Za-z]:)?(?:[\\/][^\\/\s"'`,;()]+){3,})/g,
    (_, before: string, path: string) => before + (folder(path) ?? path),
  );

const verbs: [RegExp, string][] = [
  [/edit|write|patch/, "Editing"],
  [/^read|view/, "Reading"],
  [/bash|shell|exec|command/, "Running"],
  [/grep|glob|find|^search/, "Searching"],
];

/** The current step in plain words. */
export function doing(session?: AgentEntity_Serialize["session"]) {
  const tool = session?.currentTool;
  if (!tool) return;
  const name = tool.name.toLowerCase();
  if (name.startsWith("mcp__")) return `Using ${tool.name.split("__")[1]}`;
  if (name.startsWith("web")) return "Searching the web";
  if (/^(task|agent)$/.test(name)) return "Starting an agent";
  const verb = verbs.find(([match]) => match.test(name))?.[1];
  if (!verb) return `Using ${tool.name}`;
  const [text] = tool.inputPreview.trim().split("\n");
  // A file is known by its name. Anything else there is the content of a change.
  return /^(Ed|Rea)/.test(verb)
    ? `${verb} ${/^[^*{]+$/.test(text) ? folder(text) : "files"}`
    : `${verb} ${text}`;
}

/** Session ids Terax already shows, spelled like the keys of found sessions. */
export const sessionKey = (agent?: OrchAgent_Serialize) =>
  agent?.native?.kind === "codex"
    ? `codex:${agent.native.threadId}`
    : `claude:${agent?.native?.sessionId}`;
export const terminalKey = (terminal?: AgentEntity_Serialize) =>
  `${terminal?.session?.agent}:${terminal?.session?.sessionId}`;

export function sessionOf(t: AgentEntity_Serialize, pane?: FoundPane) {
  if (t.session?.sessionId) return terminalKey(t);
  if (
    t.session &&
    pane?.tabId != null &&
    pane.tabId === t.tabId &&
    pane.leafId != null &&
    pane.leafId === t.leafId &&
    pane.key?.startsWith(`${t.session.agent}:`)
  )
    return pane.key;
}

// The terminal topic can move ahead of discovery on /new or a hook.
function titleMatch(terminal: AgentEntity_Serialize, pane?: FoundPane) {
  const match = pane?.titleMatch;
  return match &&
    !pane.key &&
    terminal.session?.agent === "codex" &&
    !terminal.session.sessionId &&
    terminal.tabId === pane.tabId &&
    terminal.title === match.name
    ? match
    : undefined;
}

/** There can be hundreds of these, and they seldom change. */
const known = new WeakMap<
  FoundSession,
  { item: AgentItem; trees: Sources["worktrees"] }
>();
function outside(own: FoundSession, from: Sources): AgentItem {
  const { presence, startedAt, lastActiveAt, parent } = own;
  const saved = presence === "saved";
  const last = known.get(own);
  if (last && last.trees === from.worktrees) return last.item;
  const item: AgentItem = {
    agent: own.provider,
    name:
      short(own.name ?? "") ||
      (saved ? `Untitled ${shortAgent(own.provider)} session` : "New session"),
    title: own.name ?? undefined,
    untitled: !own.name,
    unsure: own.possibleDuplicate,
    mark:
      presence === "working"
        ? "working"
        : presence === "waiting"
          ? "needs"
          : "",
    state: presence === "waiting" ? "needs input" : presence,
    since: own.since,
    startedAt,
    activeAt: lastActiveAt,
    where: where(own.cwd, from, own),
    worktree: own.worktree ?? (saved ? undefined : linked(own.cwd, from)),
    place: saved ? "" : places[own.place],
    model: modelName(own.model),
    effort: effortName(own.effort),
    context: own.context,
    path: own.cwd,
    project: own.projectRoot ?? "",
    liveProcessCount: own.liveProcessCount,
    parent: parent?.includes(":") ? parent : `${own.provider}:${parent}`,
    finished: saved,
    saved,
    action: own.action,
    actionKey: own.key,
    unavailable: own.unavailable,
  };
  known.set(own, { item, trees: from.worktrees });
  return item;
}

/** A failed turn ends with its reason, after whatever was already said. */
const lastParagraph = (text: string | null | undefined) =>
  text
    ?.trim()
    .split(/\n{2,}/)
    .at(-1) || null;

/** Keys: an engine id, a pty, or `pty/id` for a sub-agent inside a terminal. */
export function describe(key: string, from: Sources): AgentItem | undefined {
  const { agents, terminals } = from;
  const own = from.found?.[key];
  if (own) {
    const item = outside(own, from);
    return from.fresh?.has(key) && !item.mark
      ? { ...item, mark: "unread" }
      : item;
  }
  const agent = agents[key];
  if (agent) {
    const { phase, observed, lastResult: result, error } = agent;
    const also = from.found?.[sessionKey(agent)];
    const stale = !ended(phase) && observed.kind === "stale";
    const waitingForLead =
      !agent.parent && agent.queuedMessages > 0 && (ended(phase) || stale);
    const failed = phase === "failed" || phase === "lost";
    const trustRequired =
      failed && agent.kind === "claude" && error?.code === "trust_required";
    const done = phase === "idle" && !!result;
    const turnFailed = done && result.status === "failed";
    const mark =
      stale && !done
        ? "stale"
        : /needs/.test(phase)
          ? "needs"
          : failed || turnFailed
            ? "failed"
            : phase === "working"
              ? "working"
              : result && from.fresh?.has(key)
                ? "unread"
                : "";
    // The person went on with this session somewhere else.
    if (ended(phase) && !agent.parent && also && also.presence !== "saved")
      return outside(also, from);
    const surface = ownPane(agent);
    const terminal = terminals[surface?.ptyId ?? ""];
    const pane = surface && from.panes?.find((p) => p.ptyId === surface.ptyId);
    // A lead that a person started has no task name, only a placeholder.
    const name =
      (!agent.parent && (terminal?.title || also?.name)) ||
      (agent.name !== folder(agent.cwd) && agent.name !== agent.kind
        ? agent.name
        : "");
    const state = words(done ? result.status : phase);
    const text = result && result.preview + (result.truncated ? "…" : "");
    return {
      agent: agent.kind,
      name: short(name) || "New session",
      title: name,
      untitled: !name,
      mark,
      offline: stale,
      state: waitingForLead
        ? "results waiting for lead"
        : mark === "stale"
          ? "disconnected"
          : mark === "unread"
            ? "new result"
            : state,
      since: agent.phaseSince,
      startedAt: agent.startedAt,
      activeAt: agent.phaseSince,
      where: pane?.branch ?? where(agent.cwd, from, also) ?? pane?.worktree,
      worktree: pane?.worktree ?? also?.worktree ?? linked(agent.cwd, from),
      model: modelName(pane?.model ?? also?.model ?? agent.model),
      effort: effortName(pane?.effort ?? also?.effort ?? agent.effort),
      requested: !(pane?.model ?? also?.model),
      context:
        agent.usage?.contextTokens != null
          ? {
              tokens: agent.usage.contextTokens,
              window: agent.usage.contextWindow,
            }
          : (pane?.context ?? also?.context),
      path: agent.cwd,
      project:
        from.agentProjects?.[key] ??
        (pane
          ? (pane.projectRoot ?? "")
          : (projectAt(agent.projectRoot, from) ?? agent.projectRoot)),
      parent: agent.parent,
      trustRequired,
      news: trustRequired
        ? "Review folder trust in Claude"
        : mark === "failed"
          ? (error?.message ?? (turnFailed ? lastParagraph(text) : null))
          : mark === "working"
            ? doing(terminal?.session)
            : null,
      result: [
        (failed || (mark === "stale" && !text)) &&
          (result?.truncated || error?.message !== text) &&
          error?.message,
        text,
      ]
        .filter(Boolean)
        .join("\n\n"),
      finished: done || ended(phase),
      ended: ended(phase),
    };
  }
  const [pty, id] = key.split("/");
  const terminal = terminals[pty];
  const session = terminal?.session;
  if (!session) return;
  if (id) {
    const sub = session.subagents[id];
    return (
      sub && {
        agent: session.agent,
        name:
          sub.name || (sub.type === "general-purpose" ? "Helper" : sub.type),
        mark: sub.state === "done" ? "" : "working",
        state: sub.state === "done" ? "done" : "working",
        since: sub.startedAt,
        startedAt: sub.startedAt,
        parent: pty,
        finished: sub.state === "done",
      }
    );
  }
  const found = from.tabs?.find(({ id }) => id === terminal.tabId);
  const tab = found?.kind === "terminal" ? found : undefined;
  const path = session.cwd ?? tab?.cwd;
  const pane = from.panes?.find((pane) => pane.ptyId === terminal.ptyId);
  const identity = sessionOf(terminal, pane);
  const also = identity ? from.found?.[identity] : undefined;
  const match = titleMatch(terminal, pane);
  const unsure = session.agent !== "codex" && !identity;
  const name = match?.name || tab?.customTitle || terminal.title || also?.name;
  const { state, waitingReason } = session;
  if (also && rank(also.presence) < rank(state, waitingReason))
    return outside(also, from);
  // After a while Claude reports that it waits for a new prompt. Nothing is blocked.
  const idle = state === "needs-input" && waitingReason === "idle";
  const mark =
    /needs/.test(state) && !idle
      ? "needs"
      : state === "error"
        ? "failed"
        : state === "working"
          ? "working"
          : from.fresh?.has(key)
            ? "unread"
            : "";
  return {
    agent: session.agent,
    name:
      (tab?.customTitle ? name : short(name ?? "")) ||
      (unsure ? `${shortAgent(session.agent)} session` : "New session"),
    title: name ?? undefined,
    untitled: !name,
    unsure: !name && unsure,
    mark,
    state: idle ? "idle" : words(state),
    liveProcessCount: also?.liveProcessCount,
    since: session.stateSince,
    startedAt: match?.startedAt ?? session.startedAt,
    activeAt: match?.lastActiveAt ?? session.stateSince,
    where: pane?.branch ?? where(path, from, also) ?? pane?.worktree,
    worktree: pane?.worktree ?? also?.worktree ?? linked(path, from),
    model: modelName(pane?.model ?? also?.model),
    effort: effortName(pane?.effort ?? also?.effort),
    context: pane?.context ?? also?.context,
    path,
    project: pane
      ? (pane.projectRoot ?? "")
      : (projectAt(path, from) ?? path ?? ""),
    news:
      mark === "working"
        ? doing(session)
        : mark === "failed"
          ? session.lastMessage
          : null,
    finished: !mark,
  };
}

/** Where each row was last shown, for `arrange` to hold it there. */
export function positions(
  nodes: readonly AgentNode[],
  shown = new Map<string, number>(),
) {
  for (const { key, kids } of nodes) {
    shown.set(key, shown.size);
    positions(kids, shown);
  }
  return shown;
}

/**
 * A session that ended here and went on in another row is that row. Only its
 * session id says so. The answer names the rows that took over, also for a
 * record that was joined before and is no row now: its workers still need them.
 */
function join(
  items: Map<string, AgentItem>,
  { agents, found }: Sources,
  owners: ReadonlyMap<string, string>,
  sessions: ReadonlyMap<string, string>,
) {
  const rows = new Map<string, string>();
  const over = new Map<string, string>();
  const left = Object.keys(agents).filter((key) => {
    const { parent, native, phase, observed } = agents[key];
    if (parent || !native) return false;
    if (ended(phase) || observed.kind !== "live") return true;
    if (items.has(key)) rows.set(sessionKey(agents[key]), key);
    return false;
  });
  for (const key in found)
    if (items.has(key))
      for (const id of found[key].joined ?? []) rows.set(id, key);
  for (const [id, terminal] of sessions) {
    const key = owners.get(terminal) ?? terminal;
    if (items.has(key)) rows.set(id, key);
  }
  left.sort((a, b) => agents[b].startedAt - agents[a].startedAt);
  for (const key of left) {
    const id = sessionKey(agents[key]);
    const row = rows.get(id);
    if (row) {
      items.delete(key);
      over.set(key, row);
    } else if (items.has(key)) rows.set(id, key);
  }
  return over;
}

/**
 * Both sources as one tree: newest session first, its agents in the order they
 * started. State never moves a row. With `held`, rows already on screen keep
 * their place and new ones go last. With `frozen`, new ones wait altogether, so
 * nothing moves under the pointer.
 */
export function arrange(
  from: Sources,
  held?: ReturnType<typeof positions>,
  looked: (key: string) => unknown = () => false,
  frozen = false,
): AgentNode[] {
  const { agents, terminals, found } = from;
  const items = new Map<string, AgentItem>();
  const owners = new Map<string, string>();
  const add = (key: string, parent?: string) => {
    const item = describe(key, from);
    if (item) items.set(key, parent ? { ...item, parent } : item);
  };
  for (const key in agents) {
    const pane = ownPane(agents[key]);
    if (pane) owners.set(`${pane.ptyId}`, key);
    add(key);
  }
  const bound = new Map(from.panes?.map((p) => [String(p.ptyId), p]));
  const display = new Map<string, string>();
  // By thread, never by title: a title can be anything, even an agent's ID.
  const threads = new Map<string, string>();
  const peers = new Map<string, string>();
  const sessions = new Map<string, string>();
  for (const key in terminals) {
    const t = terminals[key];
    const pane = bound.get(key);
    const match = titleMatch(t, pane);
    if (match && !owners.has(key)) {
      if (!display.has(match.name) || t.tabId === from.activeTabId) {
        display.set(match.name, key);
        threads.set(match.key, key);
      }
      if (match.alsoIn != null) peers.set(match.name, String(match.alsoIn));
    }
    const id = sessionOf(t, pane);
    if (!id) continue;
    const other = sessions.get(id);
    if (
      !other ||
      owners.has(key) ||
      (!owners.has(other) &&
        (terminalRank(t) < terminalRank(terminals[other]) ||
          (terminalRank(t) === terminalRank(terminals[other]) &&
            t.tabId === from.activeTabId)))
    )
      sessions.set(id, key);
  }
  // A second tab may have gained proof since the last projection.
  // Keep the display grouping out of the provider session map.
  const folded = new Set<string>();
  for (const [name, peer] of peers) {
    const proved = bound.get(peer)?.key;
    const t = terminals[peer];
    if (!proved || !t || sessionOf(t, bound.get(peer)) !== proved) continue;
    const visible = sessions.get(proved);
    const picker = display.get(name);
    if (!visible || !picker) continue;
    if (!owners.has(visible) && terminals[picker].tabId === from.activeTabId)
      folded.add(visible);
    else display.set(name, visible);
  }
  for (const key in terminals) {
    if (folded.has(key)) continue;
    const t = terminals[key];
    const pane = bound.get(key);
    const match = titleMatch(t, pane);
    if (match && !owners.has(key) && display.get(match.name) !== key) continue;
    const id = sessionOf(t, pane);
    if (id && sessions.get(id) !== key) continue;
    const owner = owners.get(key);
    if (!owner) add(key);
    for (const id in terminals[key].session?.subagents)
      add(`${key}/${id}`, owner);
  }
  const shown = new Set([
    ...Object.values(agents).map(sessionKey),
    ...sessions.keys(),
  ]);
  for (const key in found)
    if (!shown.has(key) || (frozen && held?.has(key))) add(key);
  if (frozen)
    for (const [key, { saved }] of items)
      if (!saved && !held?.has(key)) items.delete(key);

  const joined = join(items, from, owners, sessions);

  const place = (key: string) => held?.get(key) ?? 1e6;
  const families = new Map<string, [string, AgentItem][]>();
  for (const entry of items) {
    const { parent } = entry[1];
    // A typed Codex lead can be represented only by its terminal or found session.
    // Of two tabs with one thread only one is listed, so take that one.
    const family =
      (parent && agents[entry[0]]
        ? [
            joined.get(parent),
            sessions.get(parent),
            threads.get(parent),
            parent,
          ]
        : [parent]
      ).find((lead) => lead && items.has(lead)) ?? "";
    const members = families.get(family);
    if (members) members.push(entry);
    else families.set(family, [entry]);
  }
  const level = (parent = ""): AgentNode[] =>
    (families.get(parent) ?? [])
      .sort(
        ([a, x], [b, y]) =>
          place(a) - place(b) ||
          (parent
            ? x.startedAt - y.startedAt
            : Number(!!x.saved) - Number(!!y.saved) ||
              (x.saved
                ? (y.activeAt ?? 0) - (x.activeAt ?? 0)
                : y.startedAt - x.startedAt)),
      )
      .map(([key, item], index, siblings) => {
        const kids = level(key);
        return {
          key,
          kids,
          folded:
            !!parent &&
            item.finished &&
            (item.mark !== "failed" || !!looked(key)) &&
            kids.every((kid) => kid.folded) &&
            !(item.trustRequired && index === siblings.length - 1),
          live: kids.reduce(
            (sum, kid) => sum + kid.live,
            agents[key] && !item.ended ? 1 : 0,
          ),
        };
      });
  return level();
}

const units: [string, number][] = [
  ["day", 1440],
  ["hour", 60],
  ["minute", 1],
];

/** "4m", or "4 minutes" in full. Nothing in the first minute. */
export function elapsed(since: number, now: number, full = false) {
  const minutes = Math.trunc((now - since) / 6e4);
  const [unit, size] = units.find(([, size]) => minutes >= size) ?? ["", 0];
  if (!unit) return "";
  const count = Math.trunc(minutes / size);
  return full
    ? `${count} ${unit}${count > 1 ? "s" : ""}`
    : `${count}${unit[0]}`;
}
