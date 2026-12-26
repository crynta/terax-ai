import { activeTerminalCwd } from "@/core/activeTerminalCwd";
import type { Tab_Serialize } from "@/core/commands";
import {
  activePane,
  type AgentNode,
  arrange,
  describe,
  folder,
  paneOf,
  projectAt,
  type Sources,
} from "./agentList";

export type Project = {
  root: string;
  name: string;
  icon: string | null;
  /** Has a tab here, or a session that is open somewhere. */
  near: boolean;
  /** Quiet sessions outside projects stay below the projects. */
  last?: boolean;
  open: AgentNode[];
  early: AgentNode[];
  /** Saved sessions the engine has not sent yet. */
  more: number;
  at: number;
};

const homes = /^(?:\/Users|\/home|[A-Za-z]:[\\/]Users)[\\/][^\\/]+[\\/]?$/;
export const title = (root: string) =>
  homes.test(root) ? "Home folder" : (folder(root) ?? (root || "No project"));

function tabProject(tab: Tab_Serialize, from: Sources) {
  if (tab.kind === "terminal") {
    if (tab.private) return;
    const pane = from.panes?.find(
      (p) => p.tabId === tab.id && p.leafId === tab.activeLeafId,
    );
    return pane
      ? (pane.projectRoot ?? undefined)
      : projectAt(activeTerminalCwd(tab), from);
  }
  return projectAt(
    "repoRoot" in tab ? tab.repoRoot : "path" in tab ? tab.path : undefined,
    from,
  );
}

/** A worker can own the focused pane, but the family stays under its lead. */
export function currentContext(nodes: readonly AgentNode[], from: Sources) {
  const tab = from.tabs?.find(({ id }) => id === from.activeTabId);
  if (tab?.kind === "terminal" && tab.private) return {};
  const active = activePane(from);
  const focused = (node: AgentNode): string | undefined => {
    if (active(node.key)) return node.key;
    for (const kid of node.kids) {
      const key = focused(kid);
      if (key) return key;
    }
  };
  for (const node of nodes) {
    const key = focused(node);
    if (key)
      return {
        key,
        lead: node.key,
        root: describe(node.key, from)?.project ?? "",
      };
  }
  return {
    root: tab && tabProject(tab, from),
  };
}

/** Project filters still leave room for the family in the terminal. */
export function visibleProjects(
  projects: Project[],
  context: ReturnType<typeof currentContext>,
  only?: Project,
) {
  const { root, lead } = context;
  const current = projects.find((project) => project.root === root);
  const rest = only ? [only] : projects;
  const active = current?.open.find(({ key }) => key === lead);
  if (!current || (only && only !== current && !active))
    return { projects: rest, separate: [] };
  const others = rest.filter((project) => project !== current);
  if (!root && active) {
    const open = current.open.filter((node) => node !== active);
    if (
      (!only || only === current) &&
      (open.length || current.early.length || current.more)
    )
      others.push({ ...current, open, last: true });
    return { projects: others, separate: [active] };
  }
  const first =
    only && only !== current && active
      ? { ...current, open: [active], early: [], more: 0 }
      : active && current.open[0] !== active
        ? {
            ...current,
            open: [active, ...current.open.filter((node) => node !== active)],
          }
        : current;
  return { projects: [first, ...others], separate: [] };
}

/**
 * Projects with tabs follow tab order. Other open projects and then history
 * follow last use. With `held`, what is on screen keeps its place.
 */
export function board(
  nodes: readonly AgentNode[],
  from: Sources,
  held?: readonly Project[],
): Project[] {
  const projects = new Map<string, Project>();
  const add = (root: string, known?: Partial<Project>) => {
    let project = projects.get(root);
    if (!project) {
      project = {
        root,
        name: title(root),
        icon: null,
        near: false,
        open: [],
        early: [],
        more: 0,
        at: 0,
        ...known,
      };
      projects.set(root, project);
    }
    return project;
  };
  for (const { root, icon, more, lastActiveAt } of from.projects ?? [])
    add(root, { icon, more, at: lastActiveAt });

  if (from.chatsMore) add("", { more: from.chatsMore });

  const tabs = new Map<string, number>();
  const seen = (root: string, index: number) =>
    tabs.set(root, Math.min(index, tabs.get(root) ?? index));
  from.tabs?.forEach((tab, index) => {
    const root = tabProject(tab, from);
    if (root) seen(root, index);
  });

  const shown = new Map(
    held?.flatMap(({ open, early }) => [
      ...open.map((node) => [node.key, false] as const),
      ...early.map((node) => [node.key, true] as const),
    ]),
  );
  const isEarly = ({ key, kids }: AgentNode): boolean =>
    !!describe(key, from)?.saved && kids.every(isEarly);
  for (const node of nodes) {
    const item = describe(node.key, from);
    if (!item) continue;
    const project = add(item.project ?? "");
    if (shown.get(node.key) ?? isEarly(node)) project.early.push(node);
    else project.open.push(node);
    const tab = paneOf(node.key, from)?.tabId;
    if (tab !== undefined) {
      const index = from.tabs?.findIndex(({ id }) => id === tab) ?? -1;
      seen(project.root, index < 0 ? 1e4 + tab : index);
    }
  }

  const before = new Map(held?.map((project, index) => [project.root, index]));
  const all = [...projects.values()].filter(
    ({ open, early, more }) => open.length || early.length || more,
  );
  const names = new Map<string, number>();
  for (const { name } of all) names.set(name, (names.get(name) ?? 0) + 1);
  for (const project of all) {
    const index = before.get(project.root);
    project.near =
      index === undefined
        ? tabs.has(project.root) || !!project.open.length
        : !!held?.[index].near;
    if (!project.root) {
      project.last =
        index === undefined
          ? !/needs|working/.test(stateOf(project, from).mark)
          : held?.[index].last;
      project.at = Math.max(
        0,
        ...[...project.open, ...project.early].map(
          ({ key }) => describe(key, from)?.activeAt ?? 0,
        ),
      );
    }
    if ((names.get(project.name) ?? 0) > 1)
      project.name =
        project.root.split(/[\\/]/).filter(Boolean).slice(-2).join("/") ||
        project.name;
  }
  return all.sort(
    (a, b) =>
      Number(!!a.last) - Number(!!b.last) ||
      (before.get(a.root) ?? 1e6) - (before.get(b.root) ?? 1e6) ||
      Number(b.near) - Number(a.near) ||
      Number(!a.root) - Number(!b.root) ||
      (a.near
        ? (tabs.get(a.root) ?? 1e6) - (tabs.get(b.root) ?? 1e6) ||
          b.at - a.at ||
          a.name.localeCompare(b.name)
        : b.at - a.at),
  );
}

export const foldText = (text: string) =>
  text
    .normalize("NFD")
    .toLowerCase()
    .replace(/\p{M}/gu, "")
    .replaceAll("ł", "l")
    .replaceAll("ø", "o")
    .replaceAll("ß", "ss")
    .replaceAll("ς", "σ");

export const wordsOf = (query: string) =>
  foldText(query).split(/\s+/).filter(Boolean);

// History has already been searched by the engine. Only in-app panes and
// agents (absent from that index) need local matching.
export function search(
  from: Sources,
  words: readonly string[],
  total: number,
  limit: number,
) {
  const localText = (node: AgentNode): string => {
    const item = describe(node.key, from);
    const own = foldText([item?.title || item?.name, item?.where].join("\n"));
    node.hit = words.every((word) => own.includes(word));
    const text = [own, ...node.kids.map(localText)].join("\n");
    if (node.folded) {
      node.folded = !words.some((word) => text.includes(word));
    }
    return text;
  };
  const hits = arrange(from)
    .flatMap((node) => {
      const item = describe(node.key, from);
      if (!item) return [];
      if (!from.found?.[node.key]) {
        const text = foldText(
          `${title(item.project ?? "")}\n${localText(node)}`,
        );
        if (!words.every((word) => text.includes(word))) return [];
        total++;
      }
      return [{ node, at: item.activeAt ?? item.startedAt }];
    })
    .sort((a, b) => b.at - a.at)
    .slice(0, 50);
  const rank = new Map(hits.map(({ node }, i) => [node.key, i]));
  // Take the newest rows globally before grouping them by project.
  const first = (p: Project) =>
    Math.min(...[...p.open, ...p.early].map((n) => rank.get(n.key) ?? 50));
  const projects = board(
    hits.slice(0, limit).map((h) => h.node),
    {
      ...from,
      chatsMore: 0,
      projects: from.projects?.map((p) => ({ ...p, more: 0 })),
    },
  )
    .map((p) => ({ ...p, near: true }))
    .sort((a, b) => first(a) - first(b));
  return { projects, total, count: hits.length };
}

/** One word for a folded project: what waits, else what works, else what is new. */
export function stateOf(project: Project, from: Sources) {
  const count = { needs: 0, working: 0, failed: 0, unread: 0 };
  const visit = ({ key, kids }: AgentNode, _: number, all: AgentNode[]) => {
    const item = describe(key, from);
    const mark = item?.mark;
    // A later worker of the same lead that succeeded settles the failure.
    const settled =
      mark === "failed" &&
      item?.parent &&
      all.some(({ key }) => {
        const next = from.agents[key];
        return (
          next?.parent === item.parent &&
          next.lastResult?.status === "completed" &&
          next.startedAt >= (item.since ?? 0)
        );
      });
    if (mark && mark in count && !settled) count[mark as keyof typeof count]++;
    kids.forEach(visit);
  };
  project.open.forEach(visit);
  const { working } = count;
  const say = (mark: string, text: string) => ({ mark, text, working });
  if (count.needs) return say("needs", "Waiting");
  if (working) return say("working", `${working} working`);
  if (count.failed) return say("failed", "Failed");
  if (count.unread) return say("unread", "Done");
  return say("", "");
}
