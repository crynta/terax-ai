import {
  type Attention_Serialize,
  commands,
  type FoundSearch_Serialize,
  type Settings_Serialize,
  type Tab_Serialize,
  type WorktreeEntry_Serialize,
} from "@/core/commands";
import { useTopic } from "@/core/state";
import { AgentRequest, shortAgent } from "@/features/agents";
import {
  type AgentAsk,
  type AgentNode,
  type AgentItem,
  type Agents,
  arrange,
  describe,
  elapsed,
  type Prompts,
  paneOf,
  positions,
  type Sources,
  type Terminals,
} from "@/features/agents/lib/agentList";
import { marked } from "@/features/agents/lib/attention";
import {
  type FoundSession,
  type FoundTopic,
  foundRows,
  foundSessions,
} from "@/features/agents/lib/foundSessions";
import {
  board,
  currentContext,
  type Project,
  search,
  stateOf,
  title,
  visibleProjects,
  wordsOf,
} from "@/features/agents/lib/projects";
import {
  contextDetail,
  contextText,
  percent,
  TIGHT,
} from "@/features/agents/lib/usage";
import { openReview } from "@/features/review";
import { ScmTooltip } from "@/features/source-control/ScmTooltip";
import { Button } from "@/ui/button";
import { EmptyState } from "@/ui/EmptyState";
import { Icon } from "@/ui/Icon";
import {
  ArrowRight01Icon,
  ArrowUpRight01Icon,
  CleanIcon,
  ComputerTerminal02Icon,
  AiBrowserIcon,
  Delete02Icon,
  Folder01Icon,
  FolderGitTwoIcon,
  GitBranchIcon,
  GitCompareIcon,
  Message02Icon,
  PlayIcon,
  PlusSignIcon,
  Search01Icon,
  StopCircleIcon,
  TextAlignLeftIcon,
  UserBlock01Icon,
  ViewIcon,
  ViewOffSlashIcon,
} from "@hugeicons/core-free-icons";
import {
  type ComponentProps,
  createEffect,
  createMemo,
  createSignal,
  type Element as View,
  For,
  mapArray,
  onCleanup,
  Show,
  untrack,
} from "solid-js";
import { GUARD_MS, want } from "./AgentCard";
import { AgentMessage, reason } from "./AgentMessage";
import { PullBadge } from "@/features/github/PullBadge";
import { AnswerText } from "./AnswerText";
import { ProjectIcon, ProjectPicker, SearchField } from "./ProjectPicker";
import { TrustHelp } from "./TrustHelp";
import { busy, type Hidden, isHidden, namesOf, put, split } from "./lib/hidden";
import { IS_MAC } from "@/core/platform";
import { MenuActions } from "@/ui/menu-items";
import { type MenuAnchor, MenuPopup } from "@/ui/menu-popup";
import "./mark.css";
import "./agents.css";

// Kept outside the view, like the drafts: what is open survives a look at Files.
const [opened, setOpened] = createSignal<Readonly<Record<string, boolean>>>({});
const toggle = (key: string, open: boolean) =>
  setOpened((current) => ({ ...current, [key]: open }));
const isOpen = (key: string) => opened()[key];
// Which projects are folded, and the one chosen, hold until the person says otherwise.
const FOLDS = "terax.agents.folded";
const readFolds = (): Record<string, boolean> => {
  try {
    return JSON.parse(localStorage.getItem(FOLDS) ?? "{}") ?? {};
  } catch {
    return {};
  }
};
const [folds, setFolds] = createSignal<Readonly<Record<string, boolean>>>(
  readFolds(),
);
const fold = (root: string, closed: boolean) =>
  setFolds((current) => {
    const { [root]: _, ...rest } = current;
    const next = closed ? { ...rest, [root]: true } : rest;
    try {
      localStorage.setItem(FOLDS, JSON.stringify(next));
    } catch {
      /* storage may be unavailable */
    }
    return next;
  });
const [chosen, setChosen] = createSignal<string>();
const RECENT = 6;
const EARLIER = 3;
const STEP = 20;
const RESULTS = 20;
const STARTED = new Intl.DateTimeFormat(undefined, {
  day: "numeric",
  month: "short",
  hour: "numeric",
  minute: "2-digit",
});
const REST_MS = 4000;
const flat = (nodes: readonly AgentNode[]): AgentNode[] =>
  nodes.flatMap((node) => [node, ...flat(node.kids)]);
const same = (a: unknown, b: unknown) =>
  JSON.stringify(a) === JSON.stringify(b);

function Action(props: {
  label: string;
  icon: ComponentProps<typeof Icon>["icon"];
  "data-search"?: string;
  onClick(): void;
}) {
  return (
    <ScmTooltip
      label={props.label}
      side="top"
      size="icon"
      variant="ghost"
      class="size-6 text-muted-foreground hover:text-foreground"
      aria-label={props.label}
      data-search={props["data-search"]}
      onClick={props.onClick}
    >
      <Icon icon={props.icon} size={16} strokeWidth={2} />
    </ScmTooltip>
  );
}

/** One quiet line that stands for the rows it folds away. */
function Fold(props: {
  text: string;
  open: boolean | undefined;
  fresh?: boolean;
  onToggle(open: boolean): void;
  onHide?: () => void;
}) {
  return (
    <div class="agent-head" data-mark={props.fresh ? "unread" : ""}>
      <button
        type="button"
        data-row=""
        data-fold=""
        class="agent-row agent-fold"
        aria-expanded={props.open ? "true" : "false"}
        onClick={() => props.onToggle(!props.open)}
        onKeyDown={(event) => {
          if (!/^(Backspace|Delete)$/.test(event.key)) return;
          event.preventDefault();
          props.onHide?.();
        }}
      >
        <Icon
          icon={ArrowRight01Icon}
          size={12}
          strokeWidth={2}
          class={["agent-chevron", props.open && "rotate-90"]}
        />
        <span class="agent-name">{props.text}</span>
        <span class="agent-end">
          <i />
        </span>
      </button>
      <Show when={props.onHide}>
        <span class="agent-actions">
          <Action
            label="Hide"
            icon={ViewOffSlashIcon}
            onClick={() => props.onHide?.()}
          />
        </span>
      </Show>
    </div>
  );
}

type RowAction = {
  label: string;
  /** Where it needs more words than a menu has room for. */
  tip?: string;
  icon: ComponentProps<typeof Icon>["icon"];
  shortcut?: string;
  select(): void;
};
type RowMenu = {
  anchor: MenuAnchor;
  actions(): RowAction[];
};

function closedText(reason: AgentItem["unavailable"]) {
  switch (reason) {
    case "folderGone":
      return "This session’s folder no longer exists.";
    case "inUseElsewhere":
      return "This session is in use elsewhere.";
    default:
      return "Terax could not verify that this session can be opened.";
  }
}

/** Marks a session that is open outside Terax. */
const Away = () => (
  <Icon
    icon={ArrowUpRight01Icon}
    size={11}
    strokeWidth={2}
    class="agent-away"
  />
);

/** The state as a sentence, for the tooltip and the spoken label. */
function sentence(item: AgentItem, now: number) {
  const ago = elapsed(item.activeAt ?? now, now, true);
  const time = elapsed(item.since ?? now, now, true);
  switch (item.mark) {
    case "working":
      return time ? `working for ${time}` : "working";
    case "needs":
      return "waiting for you";
    case "unread":
      return "finished, not read yet";
    case "":
      return ago ? `last active ${ago} ago` : item.state;
    default:
      return item.state;
  }
}
const states: Partial<Record<string, string>> = {
  needs: "Waiting",
  failed: "Failed",
  unread: "Done",
  stale: "Disconnected",
};
const modes: Partial<Record<string, string>> = {
  ask: "Asks before it acts",
  autoEdits: "Edits files without asking",
  auto: "Works without asking you",
  never: "Never asks",
};

export function AgentsView(props: {
  tabs?: readonly Tab_Serialize[];
  activeTabId?: number | null;
  /** Without a folder, in the one on screen. */
  onLaunch?(cwd?: string): void;
  onOpenFolder?(cwd: string): void;
  onActivate(tabId: number, leafId: number): void;
  /** Also shows the newest output. */
  onLand(tabId: number, leafId: number): Promise<unknown>;
  onOpenTab(tabId: number): void;
  /** A question that no terminal shows is answered in the bell. */
  onAnswer?(session: string): void;
  renderIcon(agent: string): View;
}) {
  const agentTopic = useTopic("orchestration:agents") as { value?: Agents };
  const promptTopic = useTopic("orchestration:prompts") as { value?: Prompts };
  const attention = useTopic("attention") as { value?: Attention_Serialize };
  const lines = () => attention.value?.lines ?? [];
  const terminalTopic = useTopic("agents") as { value?: Terminals };
  const foundTopic = useTopic("agents:found") as { value?: FoundTopic };
  const agents = () => agentTopic.value ?? {};
  const [pointing, setPointing] = createSignal(false);
  const [moving, setMoving] = createSignal(false);
  const checkouts = useTopic("agents:checkouts") as {
    value?: Pick<WorktreeEntry_Serialize, "path" | "branch" | "isMain">[];
  };
  const trees = createMemo(
    () => (checkouts.value ?? []).map((tree) => ({ ...tree })),
    { equals: same },
  );
  // Keep the description cache for unchanged rows. A reconnect can
  // reconcile a store entry in place, so track its fields as well as its key.
  const rows = mapArray(
    () => foundRows(foundTopic.value),
    (item) => createMemo(() => ({ ...item })),
  );
  const found = createMemo<Record<string, FoundSession>>((previous) => {
    const next = Object.fromEntries(rows().map((row) => [row().key, row()]));
    return pointing() && foundTopic.value ? { ...previous, ...next } : next;
  });
  const [now, setNow] = createSignal(Date.now());
  const timer = setInterval(() => setNow(Date.now()), 1e4);
  onCleanup(() => clearInterval(timer));
  const known = (): Sources => ({
    agents: agents(),
    terminals: terminalTopic.value ?? {},
    tabs: props.tabs,
    activeTabId: props.activeTabId,
    found: found(),
    projects: foundTopic.value?.projects,
    chatsMore: foundTopic.value?.chatsMore,
    panes: foundTopic.value?.panes,
    agentProjects: foundTopic.value?.agentProjects,
    worktrees: trees(),
  });
  const marks = createMemo(() => marked(lines(), known()), {
    equals: (a, b) =>
      same([...a.fresh], [...b.fresh]) && same([...a.open], [...b.open]),
  });
  const fresh = createMemo<ReadonlySet<string>>(
    () => new Set(marks().fresh.keys()),
    { equals: (a, b) => same([...a], [...b]) },
  );
  const sources = (): Sources => ({ ...known(), fresh: fresh() });
  let section!: HTMLElement;
  let list!: HTMLUListElement;
  const stops = () => [
    ...section.querySelectorAll<HTMLElement>("[data-row]:not(:disabled)"),
  ];

  // A pointer that only rests here must not hold the list back for long.
  let rest: ReturnType<typeof setTimeout> | undefined;
  const point = (on: boolean) => {
    clearTimeout(rest);
    setPointing(on);
    if (on) rest = setTimeout(() => setPointing(false), REST_MS);
  };
  onCleanup(() => clearTimeout(rest));
  const held = () =>
    pointing() || (moving() && list.contains(document.activeElement));
  const tree = createMemo<AgentNode[]>(
    (previous) =>
      arrange(
        sources(),
        held() && previous ? positions(previous) : undefined,
        (key) => !marks().open.has(key),
        pointing() && !!previous,
      ),
    { equals: same },
  );
  const settings = useTopic("settings") as { value?: Settings_Serialize };
  const [kept, setKept] = createSignal<Hidden>();
  const hidden = (): Hidden => kept() ?? settings.value?.hiddenSessions ?? {};
  const keep = (next: Hidden) => {
    setKept(next);
    void commands
      .settingsUpdate({ hiddenSessions: next as Record<string, number> }, null)
      .catch(console.error);
  };
  const parts = createMemo(
    () => split(tree(), (node) => isHidden(node, known(), hidden())),
    { equals: same },
  );
  const listed = () => parts().listed;
  // Whatever goes on is back for good, not only until it rests again.
  createEffect(
    () =>
      flat(tree()).filter(
        (node) =>
          namesOf(node.key, known()).some((name) => hidden()[name]) &&
          busy(node, known()),
      ),
    (back) => {
      if (back.length)
        keep(
          back.reduce(
            (rest, node) => put(node, untrack(known), rest, false),
            untrack(hidden),
          ),
        );
    },
  );
  const projects = createMemo<Project[]>(
    (previous) => board(listed(), sources(), held() ? previous : undefined),
    { equals: same },
  );
  /** With one project there is nothing to tell apart. */
  const solo = () => projects().length < 2;
  const only = () =>
    solo() ? undefined : projects().find(({ root }) => root === chosen());

  const context = createMemo<ReturnType<typeof currentContext>>(
    (previous) =>
      held() && previous ? previous : currentContext(listed(), sources()),
    { equals: same },
  );
  // Not held, so a click shows at once where it went.
  const here = createMemo(() => currentContext(listed(), sources()).key);
  const at = () => context().root;

  const [query, setQuery] = createSignal<string>();
  const words = createMemo(() => wordsOf(query() ?? ""), { equals: same });
  const request = createMemo(
    () => {
      const text = query()?.trim();
      if (!text || !words().length) return;
      return {
        text,
        revision: foundTopic.value?.searchRevision,
        root: foundTopic.value?.projectRoot,
      };
    },
    { equals: same },
  );
  const [reply, setReply] = createSignal<{
    request: NonNullable<ReturnType<typeof request>>;
    result?: FoundSearch_Serialize;
  }>();
  let pending = false;
  createEffect(request, (next) => {
    setReply(undefined);
    if (!next) {
      if (pending) void foundSessions.search("").catch(() => {});
      pending = false;
      return;
    }
    let cancelled = false;
    pending = true;
    void foundSessions.search(next.text).then(
      (result) => {
        if (!cancelled) {
          pending = false;
          setReply({ request: next, result });
        }
      },
      () => {
        if (!cancelled) {
          pending = false;
          setReply({ request: next });
        }
      },
    );
    return () => {
      cancelled = true;
    };
  });
  const result = () =>
    reply()?.request === request() ? reply()?.result : undefined;
  const searchSources = createMemo<Sources>(() => {
    const base = sources();
    if (!request()) return base;
    const rows = result()?.sessions ?? [];
    return {
      ...base,
      found: Object.fromEntries(
        rows.map((row) => [row.key, base.found?.[row.key] ?? row]),
      ),
    };
  });
  const [cap, setCap] = createSignal(RESULTS);
  const matches = createMemo(() =>
    request()
      ? search(searchSources(), words(), result()?.total ?? 0, cap())
      : undefined,
  );
  const visible = createMemo(() => {
    const filtered = matches();
    if (filtered) return { projects: filtered.projects, separate: [] };
    return visibleProjects(projects(), context(), only());
  });
  const shown = () => visible().projects;
  const separate = () => visible().separate;
  const hits = () => matches()?.count ?? 0;
  const ungrouped = () =>
    !!words().length || !!only() || (solo() && !separate().length);
  const near = createMemo(() =>
    ungrouped()
      ? shown()
      : shown().filter((project) => project.near && !project.last),
  );
  const others = createMemo(() =>
    ungrouped() ? [] : shown().filter(({ near, last }) => !near && !last),
  );
  const outside = createMemo(() =>
    ungrouped() ? [] : shown().filter(({ last }) => last),
  );
  const hiddenRows = () => {
    const root = only()?.root;
    return parts().hidden.filter(
      ({ key }) =>
        !words().length &&
        (root === undefined || describe(key, known())?.project === root),
    );
  };
  /** Puts them away, or shows them again. */
  const hide = (nodes: AgentNode[], away: boolean) => {
    const index = stops().indexOf(document.activeElement as HTMLElement);
    for (const { key } of flat(nodes)) seen(key);
    keep(
      nodes.reduce((rest, node) => put(node, sources(), rest, away), hidden()),
    );
    // With the last one the whole part goes, and the focus with it.
    requestAnimationFrame(() => {
      if (index >= 0 && document.activeElement === document.body)
        (stops()[index] ?? stops().at(-1))?.focus();
    });
  };
  const seen = (key: string) => {
    const line = marks().fresh.get(key);
    if (line)
      void commands.attentionSeen(line.id, line.version).catch(console.error);
    return line;
  };
  const hideable = (node: AgentNode) =>
    !!settings.value &&
    !!namesOf(node.key, sources()).length &&
    !busy(node, sources());
  /** With nothing open anywhere, the projects are the list. */
  const allOpen = () =>
    opened().others ??
    !(near().length || separate().length || outside()[0]?.near);
  const expandedByDefault = (project: Project) =>
    project.root && project.near && (at() ?? near()[0]?.root) === project.root;
  const closed = (project: Project) =>
    ungrouped()
      ? false
      : expandedByDefault(project)
        ? !!folds()[project.root]
        : !isOpen(`other:${project.root}`);
  const flip = (project: Project) => {
    if (expandedByDefault(project)) fold(project.root, !closed(project));
    else toggle(`other:${project.root}`, closed(project));
  };
  const scanning = () => !!foundTopic.value?.scanning;

  // Going to another session shows where it is, but never moves what is pointed at.
  const [over, setOver] = createSignal(false);
  let went = "";
  createEffect(
    () => [over(), here(), at()] as const,
    ([over, key, root]) => {
      if (over || !key || went === `${key} ${root}`) return;
      went = `${key} ${root}`;
      if (root && untrack(folds)[root]) fold(root, false);
      const frame = requestAnimationFrame(() =>
        section
          .querySelector("[data-row][aria-current]")
          ?.scrollIntoView?.({ block: "nearest" }),
      );
      return () => cancelAnimationFrame(frame);
    },
  );

  const watch = (on: boolean) => void foundSessions.watch(on).catch(() => {});
  watch(true);
  onCleanup(() => watch(false));

  const [writing, setWriting] = createSignal<string>();

  const clearable = () =>
    [...positions(listed()).keys()].filter(
      (key) =>
        agents()[key] &&
        describe(key, sources())?.ended &&
        !marks().open.has(key),
    );
  const [menu, setMenu] = createSignal<RowMenu>();
  const openTerminal = async (key: string) => {
    const pane = paneOf(key, sources());
    if (pane) {
      props.onActivate(pane.tabId, pane.leafId);
      return;
    }
    const { tabId } = await commands.orchOpenTerminal(key).catch((error) => {
      throw error.code === "agent_unavailable" ? { code: "noTerminal" } : error;
    });
    props.onOpenTab(tabId);
  };
  /** Focus must not fall out of the panel when what held it goes away. */
  const passFocus = (back?: () => void) => {
    let element: HTMLElement | undefined;
    onCleanup(() => {
      if (!element?.contains(document.activeElement)) return;
      if (back) return back();
      const all = stops();
      const index = all.findIndex((stop) => element?.contains(stop));
      const next = all
        .slice(index + 1)
        .find((stop) => !element?.contains(stop));
      (next ?? all[index - 1])?.focus();
    });
    return (value: HTMLElement) => {
      element = value;
    };
  };

  const openFound = async (key: string) => {
    await foundSessions.open(key);
  };

  const each = (
    nodes: () => AgentNode[],
    depth: number,
    early = false,
    dated = false,
  ) => (
    <For each={nodes()} keyed={(node) => node.key}>
      {(node) => (
        <Row node={node()} depth={depth} early={early} dated={dated} />
      )}
    </For>
  );

  function Row(row: {
    node: AgentNode;
    depth: number;
    early: boolean;
    /** Named by its start, among others that have no title either. */
    dated: boolean;
  }) {
    const key = untrack(() => row.node.key);
    const depth = untrack(() => row.depth);
    const fold = `${key}+`;
    const item = createMemo(() => describe(key, searchSources()), {
      equals: same,
    });
    const agent = () => agents()[key];
    const backgroundLead = () => {
      const a = agent();
      const details = item();
      return (
        a?.kind === "claude" &&
        a.surface.kind === "headless" &&
        a.native?.kind === "claude" &&
        a.native.shortId === null &&
        a.parent === null &&
        details &&
        !details.ended &&
        !details.offline
      );
    };
    const pane = () => paneOf(key, sources());
    const active = () => here() === key;
    const folded = () => row.node.kids.filter((kid) => kid.folded);
    /** Closed, only what is on screen or being read is left of them. */
    const kept = ({ key, kids }: AgentNode): boolean =>
      here() === key || isOpen(key) || kids.some(kept);
    /** A failure its lead knows about is no news, but it is no success either. */
    const foldText = () => {
      const all = folded().length;
      const failed = folded().filter(
        ({ key }) => describe(key, sources())?.mark === "failed",
      ).length;
      return [
        all > failed && `${all - failed} finished`,
        failed && `${failed} failed`,
      ]
        .filter(Boolean)
        .join(", ");
    };
    // Between two steps the last one stays, so the line does not flicker.
    const step = createMemo<string | undefined>((last) =>
      item()?.mark === "working" ? (item()?.news ?? last) : undefined,
    );
    const asked = (): AgentAsk => ({
      id: key,
      agent: key,
      at: 0,
      prompt: Object.values(promptTopic.value ?? {}).find(
        ({ agent }) => agent === key,
      ),
      permission: terminalTopic.value?.[key]?.session?.pendingPermissions[0],
    });
    const currentOutside = () => active() && !item()?.project;
    const queued = () => {
      const count = agent()?.queuedMessages ?? 0;
      return count > 0 && `${count} message${count > 1 ? "s" : ""} queued`;
    };
    const news = () =>
      (!currentOutside() && step()) ||
      (!agent()?.parent && agent()?.phase === "idle" && queued()) ||
      (item()?.mark === "needs" && want(asked(), item()?.place)) ||
      (item()?.mark === "failed" && item()?.news) ||
      "";
    /** Where it works, and the app it runs in. Its mark says which agent it is. */
    const spot = () => {
      const { where, worktree, path, parent } = item() ?? {};
      if (currentOutside())
        return path ? { icon: Folder01Icon, text: title(path) } : undefined;
      // Workers share the branch of their lead, so only another one is news.
      if (!where || (parent && where === describe(parent, sources())?.where))
        return;
      return { icon: worktree ? FolderGitTwoIcon : GitBranchIcon, text: where };
    };
    const app = () => {
      const { unsure, place, saved } = item() ?? {};
      return unsure && (place || saved) ? "may be open in a tab" : place;
    };
    const label = () =>
      row.dated
        ? `Started ${STARTED.format(item()?.startedAt)}`
        : currentOutside() && item()?.untitled
          ? `${shortAgent(item()?.agent ?? "")} session`
          : (item()?.name ?? "");
    /** Two programs that write to one conversation do not see each other. */
    const twice = () => {
      const count = item()?.liveProcessCount ?? 0;
      return count > 1 && `Open ${count === 2 ? "twice" : `${count} times`}`;
    };
    const model = () =>
      item()?.model &&
      [item()?.requested && "Requested", item()?.model, item()?.effort]
        .filter(Boolean)
        .join(" ");
    const context = () => {
      const used = item()?.context;
      const full = percent(used);
      if (!used) return "";
      return full === undefined
        ? `context ${contextDetail(used)}`
        : `context ${full}% full, ${contextDetail(used)}`;
    };
    const tight = () => (percent(item()?.context) ?? 0) >= TIGHT;
    const line = () =>
      news() ||
      [spot()?.text, item()?.worktree && "in a worktree", app()]
        .filter(Boolean)
        .join(", ");
    const ends = () => {
      const here = item();
      if (!here) return "";
      if (here.parent && !here.mark && here.state === "completed")
        return "Done";
      return here.mark === "working"
        ? elapsed(here.since ?? now(), now())
        : (states[here.mark] ?? elapsed(here.activeAt ?? now(), now()));
    };
    const [note, setNote] = createSignal("");
    const [full, setFull] = createSignal("");
    const [stopping, setStopping] = createSignal(false);
    let noteTimer: ReturnType<typeof setTimeout> | undefined;
    onCleanup(() => clearTimeout(noteTimer));
    const say = (text: string) => {
      clearTimeout(noteTimer);
      setNote(text);
      noteTimer = setTimeout(() => setNote(""), 4000);
    };
    const attempt = (action: Promise<unknown>) =>
      action.catch((error) => say(reason(error)));
    const focusRow = () =>
      element.querySelector<HTMLElement>("[data-row]")?.focus();
    let element!: HTMLLIElement;
    const hold = passFocus();
    const readable = () => item()?.finished || item()?.mark === "stale";
    const expanded = () => isOpen(key) && readable();

    createEffect(
      () =>
        expanded() &&
        agent()?.lastResult?.truncated &&
        agent().lastResult?.turn,
      (turn) => {
        setFull("");
        if (!turn) return;
        let current = true;
        commands.orchRead(key, turn).then(
          ({ text, result, truncated }) => {
            if (current && result?.turn === turn)
              setFull(text + (truncated ? "…" : ""));
          },
          () => {},
        );
        return () => {
          current = false;
        };
      },
    );

    let opening = false;
    /** A session of their own that ended. A worker ends for good. */
    const canContinue = () => {
      const { native, parent } = agent() ?? {};
      return (
        !!item()?.ended &&
        !parent &&
        native?.kind === "claude" &&
        native.shortId === null
      );
    };
    const goOn = async () => {
      if (opening) return;
      opening = true;
      clearTimeout(noteTimer);
      setNote("Checking the session…");
      try {
        props.onOpenTab(await commands.orchContinue(key));
        setNote("");
      } catch (error) {
        say(typeof error === "string" ? error : reason(error));
      } finally {
        opening = false;
      }
    };
    const canRetry = () =>
      item()?.offline &&
      agent()?.parent &&
      agent()?.native?.kind === "codex" &&
      !pane();
    const retry = async () => {
      if (opening || !canRetry()) return;
      opening = true;
      clearTimeout(noteTimer);
      setNote("Checking worker access…");
      try {
        await openTerminal(key);
        setNote("");
      } catch (error) {
        say(reason(error));
      } finally {
        opening = false;
      }
    };
    const openHere = async (action: FoundSession["action"]) => {
      if (action === "none") return say(closedText(item()?.unavailable));
      if (opening) return;
      opening = true;
      await attempt(openFound(item()?.actionKey ?? key));
      opening = false;
    };

    const result = () =>
      readable() && ((agent()?.error ? "" : full()) || item()?.result);
    const read = () => {
      seen(key);
      toggle(key, !expanded());
    };
    /** Nothing is left to open but the answer. */
    const onlyAnswer = () => {
      const { mark, ended, offline, action } = item() ?? {};
      return (
        !!result() &&
        !action &&
        !pane() &&
        (item()?.state === "failed" ||
          ((mark === "stale" || ended || offline) &&
            !canContinue() &&
            !canRetry()))
      );
    };
    /** Opens the session. The answer alone has its own button. */
    const select = () => {
      const { mark, ended, offline, action } = item() ?? {};
      if (action) return void openHere(action);
      if (onlyAnswer()) return read();
      const at = pane();
      if (at)
        return void (seen(key)
          ? props.onLand(at.tabId, at.leafId)
          : attempt(openTerminal(key)));
      if (!agent()) return;
      if (mark === "needs") return props.onAnswer?.(key);
      if (canRetry()) return void retry();
      if (canContinue()) return void goOn();
      if (mark === "stale") {
        const { observed } = agent() ?? {};
        say(
          [
            reason({ code: "connector_down" }),
            observed?.kind === "stale" && observed.reason,
          ]
            .filter(Boolean)
            .join(" "),
        );
      }
      if (offline || ended) return;
      if (result()) seen(key);
      void attempt(openTerminal(key));
    };
    const review = () => {
      const at = pane();
      const own = agent();
      const folder = own?.cwd ?? item()?.path;
      if (!folder) return;
      // The card stands beside the terminal it is about.
      if (at) props.onActivate(at.tabId, at.leafId);
      openReview({
        folder,
        follow: item()?.mark === "working",
        // Nobody reads comments sent to a worker that has ended.
        agent:
          own && !item()?.ended && !item()?.offline
            ? { key, name: own.name }
            : undefined,
      });
    };
    const stopWith = async (workers: "stop" | "detach") => {
      await commands.orchStop(key, workers);
      setStopping(false);
    };
    const stop = () => {
      if (row.node.live < 2)
        return void attempt(commands.orchStop(key, "stop"));
      focusRow();
      setStopping(true);
    };

    const isAway = () => parts().hidden.some((node) => node.key === key);
    /** A worker that still has something to do stays with its lead. */
    const canHide = () =>
      isAway() || ((!depth || row.node.folded) && hideable(row.node));
    const hideRow = () => {
      if (canHide()) hide([row.node], !isAway());
    };
    const actions = (): RowAction[] => {
      const own = agent();
      const here = item();
      if (!here) return [];
      const changes = {
        label: "Review changes",
        icon: GitCompareIcon,
        select: review,
      };
      const list: (RowAction | false | undefined)[] = !own
        ? [!!pane() && !!here.path && changes]
        : [
            !!result() &&
              !onlyAnswer() && {
                label: expanded() ? "Hide answer" : "Show answer",
                icon: TextAlignLeftIcon,
                select: read,
              },
            ...(here.ended || here.offline
              ? [
                  canContinue() && {
                    label: "Continue",
                    icon: PlayIcon,
                    select: () => void goOn(),
                  },
                  !!canRetry() && {
                    label: "Retry and open terminal",
                    icon: ComputerTerminal02Icon,
                    select: () => void retry(),
                  },
                  changes,
                  {
                    label: "Remove",
                    tip:
                      here.mark === "stale"
                        ? "Remove from this list. It may still be running."
                        : undefined,
                    icon: Delete02Icon,
                    select: () => void attempt(commands.orchRemove(key)),
                  },
                ]
              : [
                  here.mark === "needs" && {
                    label: "Open terminal",
                    icon: ComputerTerminal02Icon,
                    select: () => void attempt(openTerminal(key)),
                  },
                  {
                    label: "Message",
                    icon: Message02Icon,
                    select: () => setWriting(key),
                  },
                  changes,
                  !!backgroundLead() && {
                    label: "Take back permission to work with agents",
                    icon: UserBlock01Icon,
                    select: () => void attempt(commands.backgroundRevoke(key)),
                  },
                  { label: "Stop", icon: StopCircleIcon, select: stop },
                ]),
          ];
      const all = list.filter((action): action is RowAction => !!action);
      if (canHide())
        all.push({
          label: isAway() ? "Show" : "Hide",
          icon: isAway() ? ViewIcon : ViewOffSlashIcon,
          shortcut: IS_MAC ? "⌫" : "Del",
          select: hideRow,
        });
      return all;
    };
    /** The menu has them all. A fifth would cover the title. */
    const buttons = () =>
      actions().filter(({ select }, at) => select !== hideRow || at < 4);
    /** At the pointer, or under the row when a key asks for it. */
    const openMenu = (
      event: Event & { currentTarget: HTMLElement; clientX?: number },
      y?: number,
    ) => {
      event.preventDefault();
      const trigger = event.currentTarget;
      const box = trigger.getBoundingClientRect();
      setMenu({
        anchor: {
          trigger,
          x: event.clientX || box.left + 24,
          y: y || box.bottom,
        },
        actions: () => [
          ...(item()?.action === "none" ||
          item()?.mark === "needs" ||
          onlyAnswer() ||
          canContinue() ||
          canRetry()
            ? []
            : [{ label: "Open", icon: ComputerTerminal02Icon, select }]),
          ...actions(),
        ],
      });
    };

    return (
      <li
        ref={(li) => {
          element = li;
          hold(li);
        }}
        data-agent=""
        tabindex={-1}
        class={[
          "agent",
          !!depth && "agent-kid",
          row.node.folded && "agent-past",
        ]}
        onFocus={(event) => {
          if (event.target === element) focusRow();
        }}
      >
        <Show when={item()}>
          {(item) => (
            <>
              <div
                class="agent-head"
                data-mark={item().mark}
                data-active={active() ? "" : undefined}
                data-saved={row.early ? "" : undefined}
                data-locked={item().action === "none" ? "" : undefined}
                data-place={item().place ? "" : undefined}
              >
                <button
                  type="button"
                  data-row=""
                  class="agent-row"
                  data-hit={row.node.hit || undefined}
                  aria-expanded={
                    onlyAnswer() ? (expanded() ? "true" : "false") : undefined
                  }
                  aria-current={active() ? "true" : undefined}
                  aria-label={[
                    label(),
                    shortAgent(item().agent),
                    sentence(item(), now()),
                    line(),
                    currentOutside() && step(),
                    twice(),
                    !row.early && model(),
                    !row.early && context(),
                  ]
                    .filter(Boolean)
                    .join(", ")}
                  title={[
                    item().title || item().name,
                    `${item().place || shortAgent(item().agent)}, ${sentence(item(), now())}`,
                    [model(), context()].filter(Boolean).join(", "),
                    item().parent && modes[agent()?.access?.approvals ?? ""],
                    [item().path, !item().unsure && item().where]
                      .filter(Boolean)
                      .join(" · "),
                    currentOutside() && step(),
                    item().action === "none"
                      ? closedText(item().unavailable)
                      : item().unsure
                        ? "Terax cannot tell if this session is already open in a tab."
                        : twice()
                          ? `${twice()}. Write in only one of them, or they can get out of sync.`
                          : undefined,
                  ]
                    .filter(Boolean)
                    .join("\n")}
                  onClick={select}
                  onContextMenu={(event) => openMenu(event, event.clientY)}
                  onKeyDown={(event) => {
                    if (/^(Backspace|Delete)$/.test(event.key)) hideRow();
                    else if (
                      event.key === "ContextMenu" ||
                      (event.key === "F10" && event.shiftKey)
                    )
                      openMenu(event);
                    else return;
                    event.preventDefault();
                  }}
                >
                  <span class="agent-mark" data-agent={item().agent}>
                    {props.renderIcon(item().agent)}
                  </span>
                  <span class="agent-text">
                    <span
                      class="agent-name"
                      data-untitled={
                        item().untitled && !active() ? "" : undefined
                      }
                    >
                      {label()}
                    </span>
                    <Show
                      when={
                        twice() ||
                        (row.early ? item().unsure : !(news() && expanded()))
                      }
                    >
                      <span class="agent-where">
                        <Show when={twice()}>
                          <span class="agent-twice">{twice()}</span>
                        </Show>
                        <Show
                          when={news()}
                          fallback={
                            <Show when={!row.early || item().unsure}>
                              <Show when={spot()}>
                                {(spot) => (
                                  <span class="agent-branch">
                                    <Icon
                                      icon={spot().icon}
                                      size={12}
                                      strokeWidth={1.75}
                                    />
                                    <span class="truncate">{spot().text}</span>
                                  </span>
                                )}
                              </Show>
                              <Show when={spot() && item().where}>
                                {(branch) => (
                                  <PullBadge
                                    folder={item().path}
                                    branch={branch()}
                                  />
                                )}
                              </Show>
                              <Show when={app()}>
                                <span class="agent-app">
                                  <Show when={!depth && item().place}>
                                    <Away />
                                  </Show>
                                  {app()}
                                </span>
                              </Show>
                            </Show>
                          }
                        >
                          <span class="agent-news">{news()}</span>
                        </Show>
                      </span>
                    </Show>
                  </span>
                  <span class="agent-end">
                    <Show when={row.early && item().place}>
                      <Away />
                    </Show>
                    <Show when={!row.early && tight()}>
                      <span class="agent-tight">
                        {contextText(item().context)} full
                      </span>
                    </Show>
                    <span>{ends()}</span>
                    <i />
                  </span>
                </button>
                <Show when={buttons().length}>
                  <span class="agent-actions">
                    <For each={buttons()} keyed={(action) => action.icon}>
                      {(action) => (
                        <Action
                          label={action().tip ?? action().label}
                          icon={action().icon}
                          onClick={() => action().select()}
                        />
                      )}
                    </For>
                  </span>
                </Show>
              </div>
              <Show when={expanded() && result()}>
                {(text) => (
                  <div
                    tabindex={0}
                    class="agent-result"
                    ref={passFocus(focusRow)}
                  >
                    <Show when={item().mark === "stale" && agent()?.lastResult}>
                      {(last) => (
                        <p class="agent-note">
                          Terax lost contact while it was working. Its last
                          answer,{" "}
                          {elapsed(last().at, now())
                            ? `${elapsed(last().at, now())} ago`
                            : "just now"}
                          :
                        </p>
                      )}
                    </Show>
                    <Show
                      when={item().trustRequired && props.onOpenFolder}
                      fallback={
                        agent()?.error ? (
                          <p class="agent-raw">{text()}</p>
                        ) : (
                          <AnswerText text={text()} folder={item().path} />
                        )
                      }
                    >
                      {(open) => <TrustHelp cwd={agent().cwd} open={open()} />}
                    </Show>
                  </div>
                )}
              </Show>
              <Show when={writing() === key}>
                <AgentMessage
                  id={key}
                  label={`Message ${item().name}`}
                  focus
                  send={(text) => commands.orchSend(key, text, false)}
                  onSent={(status) => {
                    focusRow();
                    setWriting(undefined);
                    say(status);
                  }}
                  onClose={() => {
                    focusRow();
                    setWriting(undefined);
                  }}
                />
              </Show>
              <Show when={stopping() && !item().ended}>
                <AgentRequest
                  title={`Stop its agents too? ${row.node.live - 1} still open.`}
                  guardMs={GUARD_MS}
                  failure={reason}
                  answers={[
                    {
                      label: "Stop all",
                      variant: "destructive",
                      run: () => stopWith("stop"),
                    },
                    {
                      label: "Keep them running",
                      run: () => stopWith("detach"),
                    },
                    {
                      label: "Cancel",
                      variant: "ghost",
                      run: async () => setStopping(false),
                    },
                  ]}
                />
              </Show>
              <p role="status" class="agent-note">
                {note() || (canRetry() && queued()) || ""}
              </p>
            </>
          )}
        </Show>
        <Show when={row.node.kids.length}>
          <ul class="agent-kids">
            {each(
              () => row.node.kids.filter((kid) => !kid.folded),
              depth + 1,
              row.early,
            )}
            <Show when={folded().length}>
              <li class="agent-kid agent-toggle">
                <Fold
                  text={foldText()}
                  open={isOpen(fold)}
                  fresh={folded().some(({ key }) => fresh().has(key))}
                  onToggle={(open) => toggle(fold, open)}
                  onHide={
                    folded().some(hideable)
                      ? () => hide(folded().filter(hideable), true)
                      : undefined
                  }
                />
              </li>
              {each(
                () => (isOpen(fold) ? folded() : folded().filter(kept)),
                depth + 1,
                row.early,
              )}
            </Show>
          </ul>
        </Show>
      </li>
    );
  }

  function Earlier(group: { project: Project }) {
    const key = untrack(() => `all:${group.project.root}`);
    const base = () => (solo() || only() ? RECENT : EARLIER);
    const [extra, setExtra] = createSignal(untrack(opened)[key] ? STEP : 0);
    const limit = () => (words().length ? RESULTS * 9 : base() + extra());
    const total = () => group.project.early.length + group.project.more;
    const remaining = () =>
      total() - Math.min(group.project.early.length, limit());
    const more = () => {
      const { root, early, more } = group.project;
      const next = extra() + STEP;
      if (more && early.length < base() + next)
        void foundSessions.moreFor(root).catch(console.error);
      if (total() > base()) {
        setExtra(next);
        toggle(key, true);
      }
    };
    return (
      <Show when={total()}>
        <ul>{each(() => group.project.early.slice(0, limit()), 0, true)}</ul>
        <Show when={!words().length && (remaining() || total() > base())}>
          <button
            type="button"
            data-row=""
            class="agent-more"
            onClick={() => {
              if (remaining()) return more();
              setExtra(0);
              toggle(key, false);
            }}
          >
            {remaining() ? "Show more" : "Show less"}
          </button>
        </Show>
      </Show>
    );
  }

  function Group(group: { project: Project }) {
    /** A wall of "Untitled" helps nobody. */
    const nameless = createMemo<{ open: AgentNode[]; early: AgentNode[] }>(
      () => {
        const { root, open, early } = group.project;
        const quiet = ({ key, kids }: AgentNode) => {
          const item = describe(key, sources());
          return !!(
            item?.untitled &&
            !item.mark &&
            !kids.length &&
            !paneOf(key, sources())
          );
        };
        const none = { open: [], early: [] };
        if (root || words().length) return none;
        const all = { open: open.filter(quiet), early: early.filter(quiet) };
        return all.open.length + all.early.length > 1 ? all : none;
      },
    );
    const titled = createMemo<Project>(() => ({
      ...group.project,
      open: group.project.open.filter((n) => !nameless().open.includes(n)),
      early: group.project.early.filter((n) => !nameless().early.includes(n)),
    }));
    const untitled = () => nameless().open.length + nameless().early.length;
    const shut = () => closed(group.project);
    const named = () =>
      (!solo() || !!separate().length) &&
      (words().length || group.project.root !== only()?.root);
    const current = () => !!group.project.root && at() === group.project.root;
    const state = createMemo(
      () => (shut() ? stateOf(group.project, sources()) : undefined),
      { equals: same },
    );
    // Folded, or a plain shell is on screen: then the header says where you are.
    const marks = () => current() && (shut() || !here());
    return (
      <li
        class="agent-group"
        data-current={!ungrouped() && current() ? "" : undefined}
      >
        <Show
          when={!named() && only() && (separate().length || shown().length > 1)}
        >
          <h2 class="agent-label">
            <span class="truncate">{group.project.name}</span>
          </h2>
        </Show>
        <Show when={named()}>
          <div
            class="agent-head agent-project"
            data-quiet={group.project.last ? "" : undefined}
            data-mark={state()?.mark ?? ""}
            data-active={marks() ? "" : undefined}
          >
            <h2>
              <button
                type="button"
                data-row=""
                data-fold=""
                class="agent-row"
                disabled={ungrouped()}
                aria-expanded={shut() ? "false" : "true"}
                aria-current={marks() ? "true" : undefined}
                title={group.project.root}
                onClick={() => flip(group.project)}
              >
                <ProjectIcon project={group.project} />
                <span class="agent-name">
                  <span class="truncate">{group.project.name}</span>
                  <Show when={!ungrouped()}>
                    <Icon
                      icon={ArrowRight01Icon}
                      size={11}
                      strokeWidth={2}
                      class={["agent-chevron", !shut() && "rotate-90"]}
                    />
                  </Show>
                </span>
                <span class="agent-end">
                  <span>
                    {state()?.text ||
                      (!group.project.near && shut() && group.project.at
                        ? elapsed(group.project.at, now())
                        : "")}
                  </span>
                  <i />
                </span>
              </button>
            </h2>
            <Show when={props.onLaunch && group.project.root}>
              <span class="agent-actions">
                <Action
                  label="New session here"
                  icon={PlusSignIcon}
                  onClick={() => props.onLaunch?.(group.project.root)}
                />
              </span>
            </Show>
          </div>
        </Show>
        <Show when={!shut()}>
          <Show when={titled().open.length}>
            <ul>{each(() => titled().open, 0)}</ul>
          </Show>
          <Earlier project={titled()} />
          <Show when={untitled()}>
            <Fold
              text={`${untitled()} untitled`}
              open={isOpen("untitled")}
              onToggle={(open) => toggle("untitled", open)}
            />
            <Show when={isOpen("untitled")}>
              <ul>
                {each(() => nameless().open, 0, false, true)}
                {each(() => nameless().early, 0, true, true)}
              </ul>
            </Show>
          </Show>
        </Show>
      </li>
    );
  }

  const openSearch = (text = "") => {
    setCap(RESULTS);
    setQuery(text);
  };
  const closeSearch = () => {
    setQuery(undefined);
    requestAnimationFrame(() =>
      section.querySelector<HTMLElement>("[data-search]")?.focus(),
    );
  };

  return (
    <section
      ref={section}
      aria-label="Agents"
      class="flex h-full flex-col"
      onKeyDown={(event) => {
        const target = event.target as HTMLElement;
        const all = stops();
        const index = all.indexOf(target);
        const row = target.closest<HTMLElement>("[data-agent]");
        // Out of the buttons first, then out of the panel.
        if (event.key === "Escape" && row && index < 0) {
          event.preventDefault();
          row.focus();
        }
        const next = {
          ArrowDown: index + 1,
          ArrowUp: index - 1,
          Home: 0,
          End: all.length - 1,
        }[event.key];
        if (index < 0) return;
        const unfold = { ArrowRight: "false", ArrowLeft: "true" }[event.key];
        if (
          target.dataset.fold !== undefined &&
          target.getAttribute("aria-expanded") === unfold
        )
          target.click();
        // Typing on the list looks for what is typed.
        if (
          /^[^\s/]$/u.test(event.key) &&
          !event.metaKey &&
          !event.ctrlKey &&
          !event.altKey &&
          !event.isComposing
        ) {
          event.preventDefault();
          return openSearch(event.key);
        }
        if (next === undefined) return;
        event.preventDefault();
        all[next]?.focus();
      }}
    >
      <header
        tabindex={-1}
        class="agent-top flex h-8 shrink-0 items-center gap-0.5 border-b border-border/60 px-2"
      >
        <Show
          when={query() === undefined}
          fallback={
            <SearchField
              query={query() ?? ""}
              onQuery={(text) => {
                setCap(RESULTS);
                setQuery(text);
              }}
              onClose={closeSearch}
              onDown={() => stops()[0]?.focus()}
              onEnter={() => {
                const first = section.querySelector<HTMLElement>(
                  ".agents .agent .agent-row",
                );
                if (!first) return;
                const child = first
                  .closest(".agent")
                  ?.querySelector<HTMLElement>(".agent-kids [data-hit]");
                if (child && !first.hasAttribute("data-hit"))
                  return child.focus();
                first.click();
                setQuery(undefined);
              }}
            />
          }
        >
          <Show
            when={!solo()}
            fallback={
              <span class="agent-title" title={projects()[0]?.root}>
                <Show when={!separate().length && projects()[0]}>
                  {(project) => <ProjectIcon project={project()} />}
                </Show>
                <span class="agent-name">
                  {separate().length
                    ? "Agents"
                    : (projects()[0]?.name ?? "Agents")}
                </span>
              </span>
            }
          >
            <ProjectPicker
              projects={projects()}
              chosen={only()}
              now={now()}
              state={(project) => stateOf(project, sources())}
              onChoose={setChosen}
            />
          </Show>
          <Show when={tree().length || foundTopic.value?.more}>
            <Action
              label="Search sessions"
              icon={Search01Icon}
              data-search=""
              onClick={() => openSearch()}
            />
          </Show>
        </Show>
        <Show when={clearable().length && query() === undefined}>
          <Action
            label="Clear ended"
            icon={CleanIcon}
            onClick={() => {
              for (const key of clearable())
                void commands.orchRemove(key).catch(console.error);
              stops()[0]?.focus();
            }}
          />
        </Show>
        <Show when={props.onLaunch}>
          <Action
            label="Launch agents"
            icon={PlusSignIcon}
            onClick={() => props.onLaunch?.()}
          />
        </Show>
      </header>
      <div class="agents">
        <ul
          ref={list}
          onPointerEnter={() => {
            setOver(true);
            point(true);
          }}
          onPointerMove={() => point(true)}
          onPointerLeave={() => {
            setOver(false);
            point(false);
          }}
          onFocusIn={(event) =>
            setMoving((event.target as Element).matches(":focus-visible"))
          }
          onFocusOut={(event) => {
            if (!list.contains(event.relatedTarget as Node | null))
              setMoving(false);
          }}
        >
          <Show when={separate().length}>
            <li class="agent-group" data-current="">
              <ul>{each(separate, 0)}</ul>
            </li>
          </Show>
          <For each={near()} keyed={(project) => project.root}>
            {(project) => <Group project={project()} />}
          </For>
          <Show when={others().length}>
            <li class="agent-group">
              <Fold
                text="Other projects"
                open={allOpen()}
                onToggle={(open) => toggle("others", open)}
              />
              <Show when={allOpen()}>
                <ul>
                  <For each={others()} keyed={(project) => project.root}>
                    {(project) => <Group project={project()} />}
                  </For>
                </ul>
              </Show>
            </li>
          </Show>
          <For each={outside()} keyed={(project) => project.root}>
            {(project) => <Group project={project()} />}
          </For>
          <Show when={hiddenRows().length}>
            <li class="agent-group">
              <Fold
                text="Hidden"
                open={isOpen("hidden")}
                onToggle={(open) => toggle("hidden", open)}
              />
              <Show when={isOpen("hidden")}>
                <ul>{each(hiddenRows, 0, true)}</ul>
              </Show>
            </li>
          </Show>
        </ul>
        <Show when={words().length}>
          <Show when={hits() > cap()}>
            <button
              type="button"
              data-row=""
              class="agent-more"
              onClick={() => setCap((count) => count + RESULTS)}
            >
              Show more
            </button>
          </Show>
          <p role="status" class="agent-hint">
            {reply()?.request !== request()
              ? "Searching…"
              : !result()
                ? "Session search is unavailable."
                : (matches()?.total ?? 0) > hits()
                  ? `Showing the newest ${Math.min(cap(), hits())} of ${matches()?.total} matches.`
                  : hits()
                    ? ""
                    : `Nothing found for "${query()?.trim()}".`}
          </p>
        </Show>
        <Show
          when={tree().length || foundTopic.value?.more || scanning()}
          fallback={
            <div class="agent-none">
              <EmptyState icon={AiBrowserIcon} title="No agents yet">
                <Show when={props.onLaunch}>
                  <Button
                    type="button"
                    size="xs"
                    variant="secondary"
                    onClick={() => props.onLaunch?.()}
                  >
                    Launch agents
                  </Button>
                </Show>
              </EmptyState>
            </div>
          }
        >
          <Show when={!tree().length && scanning()}>
            <p
              role="status"
              aria-label="Looking for sessions"
              class="agent-empty agent-end"
              data-mark="working"
            >
              <i />
            </p>
          </Show>
        </Show>
      </div>
      <MenuPopup anchor={menu()?.anchor} onClose={() => setMenu(undefined)}>
        {() => <MenuActions actions={() => menu()?.actions() ?? []} />}
      </MenuPopup>
    </section>
  );
}
