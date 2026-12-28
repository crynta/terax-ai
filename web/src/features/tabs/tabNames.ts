import { activeTerminalCwd } from "@/core/activeTerminalCwd";
import type {
  Tab_Serialize,
  Tab,
  TabGroup_Serialize as TabGroup,
  WorkspaceLayout,
  SpaceView_Serialize,
  WorkspaceEnv,
} from "@/core/commands";
import { parentDir } from "@/core/pathParent";
import { IS_WINDOWS } from "@/core/platform";
import { shortAgent } from "@/features/agents";
import {
  commandsEnded,
  runningPrograms,
} from "@/features/terminal/lib/runningPrograms";
import { createEffect, createMemo } from "solid-js";
import { findPlaces, placeOf, tidy } from "./places";
import { type TabAgents, tabAgent } from "./tabPresentation";

export type TabName = {
  name: string;
  /** Runs in a shell for a while already. */
  program?: string;
  /** The name holds a branch, which can change without a word. */
  branch?: boolean;
};

type Draft = TabName & {
  id: number;
  cwd: string;
  agent?: string;
  named?: boolean;
};

export function workspaceTabs(view?: SpaceView_Serialize) {
  const tabs = view?.tabs ?? [];
  const groups = new Map<number, TabGroup>();
  for (const group of view?.tabGroups ?? [])
    for (const id of group.tabs) groups.set(id, group);
  const id = view?.activeTabId ?? null;
  const current = id === null ? undefined : groups.get(id);
  const top = groups.size
    ? tabs.filter(
        (t) => !groups.has(t.id) || groups.get(t.id)?.tabs[0] === t.id,
      )
    : tabs;
  const local = current ? tabs.filter((t) => groups.get(t.id) === current) : [];
  return { top, local, groups, current, active: current?.tabs[0] ?? id };
}

const last = (path: string, count = 1) =>
  path.split("/").filter(Boolean).slice(-count).join("/") || path;

const folderOf = (tab: Extract<Tab_Serialize, { kind: "terminal" }>) => {
  const cwd = activeTerminalCwd(tab);
  return cwd ? tidy(cwd) : "";
};

const placeName = (cwd: string) => {
  const tree = placeOf(cwd)?.tree;
  return tree && cwd !== tree ? last(cwd.slice(tree.length), 2) : last(cwd);
};

function cardFor(layout: WorkspaceLayout, id: number): number[] | undefined {
  if (layout.kind === "card")
    return layout.tabs.includes(id) ? layout.tabs : undefined;
  for (const node of layout.children) {
    const members = cardFor(node, id);
    if (members) return members;
  }
}

// A file can outlive its shell. Never borrow another workspace's cwd.
export function workspaceDirectory(
  view?: SpaceView_Serialize,
  tab?: Tab,
  windows = IS_WINDOWS,
) {
  if (!tab) return null;
  if (tab.kind === "terminal")
    return tab.private ? null : activeTerminalCwd(tab);
  if ("repoRoot" in tab) return tab.repoRoot ?? null;
  const group = view?.tabGroups?.find((g) => g.tabs.includes(tab.id));
  if (view && group) {
    const local = group.layout ? cardFor(group.layout, tab.id) : group.tabs;
    for (const id of view.tabMru) {
      if (!local?.includes(id)) continue;
      const t = view.tabs.find((t) => t.id === id);
      if (t?.kind === "terminal" && !t.private) {
        const cwd = activeTerminalCwd(t);
        if (cwd) return cwd;
      }
    }
  }
  return "path" in tab && tab.path
    ? parentDir(tab.path, windows, "") || null
    : null;
}

export function workspaceRoot(tab: Tab_Serialize) {
  const dir = workspaceDirectory(undefined, tab);
  if (!dir) return;
  const path = tidy(dir);
  return placeOf(path)?.root ?? path;
}

/** Each is tried where different folders still have the same name. */
const details: ((draft: Draft) => Partial<TabName>)[] = [
  ({ agent, cwd }) => {
    if (agent) return cwd ? { name: `${agent} · ${placeName(cwd)}` } : {};
    const tree = placeOf(cwd)?.tree;
    if (!tree) return { name: last(cwd, 2) };
    return cwd === tree ? {} : { name: `${last(tree)}/${placeName(cwd)}` };
  },
  ({ name, cwd }) => {
    // The main checkout keeps its plain name, so only the others need a word.
    const { tree, root, branch } = placeOf(cwd) ?? {};
    return branch && tree !== root
      ? { name: `${name} · ${branch}`, branch: true }
      : {};
  },
  ({ agent, cwd }) => {
    const tree = placeOf(cwd)?.tree;
    const name = !tree
      ? cwd
      : cwd === tree
        ? last(tree, 2)
        : last(tree) + cwd.slice(tree.length);
    return { name: agent ? `${agent} · ${name}` : name };
  },
];

// A tab keeps its number while its name is shared, whatever its neighbours do.
const numbers = new Map<string, { name: string; number: number }>();

const grouped = (drafts: readonly Draft[]) => {
  const groups = new Map<string, Draft[]>();
  for (const draft of drafts) {
    const same = groups.get(draft.name);
    if (same) same.push(draft);
    else groups.set(draft.name, [draft]);
  }
  return [...groups.values()].filter((group) => group.length > 1);
};

export function tabNames(
  tabs: readonly Tab_Serialize[],
  agents?: TabAgents,
  local = false,
  workspaces?: ReadonlyMap<number, TabGroup>,
): ReadonlyMap<number, TabName> {
  const keyOf = (id: number) => `${workspaces ? "top" : local} ${id}`;
  const names = new Map<number, TabName>();
  const drafts: Draft[] = [];
  for (const tab of tabs) {
    if (workspaces && (tab.kind !== "terminal" || !tab.private)) {
      const dir = workspaceRoot(tab);
      drafts.push({
        id: tab.id,
        name:
          (tab.kind === "terminal" && tab.customTitle) ||
          (dir ? last(dir) : tab.title),
        named: tab.kind === "terminal" && !!tab.customTitle,
        cwd: dir ?? "",
      });
      continue;
    }
    if (tab.kind !== "terminal") {
      names.set(tab.id, { name: tab.title });
      continue;
    }
    const entry = tabAgent(agents, tab);
    const given = tab.customTitle || entry?.title;
    if (given) {
      names.set(tab.id, { name: given });
      continue;
    }
    const { id } = tab;
    const cwd = folderOf(tab);
    const agent = entry?.session ? shortAgent(entry.session.agent) : undefined;
    const program =
      agent || tab.private
        ? undefined
        : runningPrograms().get(tab.activeLeafId);
    const draft: Draft = {
      id,
      cwd,
      agent,
      program,

      name: agent ?? (cwd ? placeName(cwd) : tab.title),
    };
    // The top strip already identifies the workspace.
    const place = local && !agent ? placeOf(cwd) : undefined;
    if (place && cwd === place.tree) {
      const { root, tree, branch } = place;
      if (tree === root) draft.name = "Shell";
      else if (branch) Object.assign(draft, { name: branch, branch: true });
    }
    drafts.push(draft);
  }
  if (workspaces) {
    for (const same of grouped(drafts)) {
      for (const entry of same) {
        const tab = tabs.find((t) => t.id === entry.id);
        if (tab?.kind === "editor" && !workspaces.has(entry.id))
          entry.name += ` · ${tab.title}`;
      }
    }
  }
  for (const detail of details)
    for (const group of grouped(drafts)) {
      if (group.some((draft) => draft.named)) continue;
      if (new Set(group.map(({ cwd }) => cwd)).size < 2) continue;
      const next = group.map((draft) => ({ ...draft, ...detail(draft) }));
      if (new Set(next.map(({ name }) => name)).size > 1)
        for (const [index, draft] of group.entries())
          Object.assign(draft, next[index]);
    }
  const shared = new Set<number>();
  for (const group of grouped(drafts)) {
    const taken = new Set<number>();
    for (const { id, name } of group) {
      shared.add(id);
      const old = numbers.get(keyOf(id));
      if (old?.name === name && !taken.has(old.number)) taken.add(old.number);
      else numbers.delete(keyOf(id));
    }
    for (const draft of group) {
      let number = numbers.get(keyOf(draft.id))?.number ?? 1;
      if (!numbers.has(keyOf(draft.id))) {
        while (taken.has(number)) number++;
        taken.add(number);
        numbers.set(keyOf(draft.id), { name: draft.name, number });
      }
      if (number > 1) draft.name += ` ${number}`;
    }
  }
  for (const { id, name, program, branch } of drafts) {
    if (!shared.has(id)) numbers.delete(keyOf(id));
    names.set(id, { name, program, branch });
  }
  return names;
}

export const nameText = (name?: TabName) =>
  [name?.name, name?.program].filter(Boolean).join(" · ");

/** Keeps the facts behind the names of these tabs up to date. */
export function createTabNames(options: {
  tabs(): readonly Tab_Serialize[];
  agents(): TabAgents | undefined;
  env(): WorkspaceEnv | undefined;
  activeId?(): number | null;
  local?: boolean;
  workspaces?(): ReadonlyMap<number, TabGroup> | undefined;
}) {
  const names = createMemo(() =>
    tabNames(
      options.tabs(),
      options.agents(),
      options.local,
      options.workspaces?.(),
    ),
  );
  const folders = createMemo(
    () => [
      ...new Set(
        options.tabs().flatMap((tab) => {
          const cwd =
            tab.kind === "terminal" && !tab.private ? folderOf(tab) : "";
          return cwd ? [cwd] : [];
        }),
      ),
    ],
    { equals: (a, b) => a.join("\n") === b.join("\n") },
  );
  createEffect(
    () => [folders(), options.env()] as const,
    ([paths, env]) => findPlaces(paths, env),
  );
  const dated = createMemo(() =>
    [...names().values()].some(({ branch }) => branch),
  );
  createEffect(
    () => dated() && [commandsEnded(), options.activeId?.()],
    (changed) => {
      if (changed) findPlaces(folders(), options.env(), true);
    },
  );
  return names;
}
