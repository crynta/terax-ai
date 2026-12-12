import type {
  Activity,
  AgentEntity_Serialize,
  PaneNode_Serialize,
  Tab_Serialize,
} from "@/core/commands";
import { FileIcon } from "@/ui/FileIcon";
import { Icon } from "@/ui/Icon";
import {
  AiBrowserIcon,
  ChatGptIcon,
  CheckmarkCircle01Icon,
  ClaudeIcon,
  Clock01Icon,
  CodeIcon,
  ComputerTerminal02Icon,
  GitCompareIcon,
  Globe02Icon,
  GoogleGeminiIcon,
  Grok02Icon,
  IncognitoIcon,
  Message02Icon,
} from "@hugeicons/core-free-icons";
import { createMemo, Match, Switch } from "solid-js";

export type TabAgents = Readonly<
  Record<string, AgentEntity_Serialize | undefined>
>;

const priority: Record<Activity, number> = {
  idle: 1,
  finished: 2,
  working: 3,
  attention: 4,
};

function containsLeaf(tree: PaneNode_Serialize, leafId: number): boolean {
  return tree.kind === "leaf"
    ? tree.id === leafId
    : tree.children.some((child) => containsLeaf(child, leafId));
}

function tabActivity(
  agents: TabAgents | undefined,
  tab: Extract<Tab_Serialize, { kind: "terminal" }>,
) {
  let state: Activity | null = null;
  let agent: string | null = null;
  for (const entry of Object.values(agents ?? {})) {
    if (!entry?.activity) continue;
    const belongs =
      entry.tabId === tab.id ||
      (entry.tabId === null &&
        entry.leafId !== null &&
        containsLeaf(tab.tree, entry.leafId));
    if (!belongs) continue;
    const name = entry.session?.agent ?? null;
    if (entry.activity === "idle" && !name) continue;
    if (!state || priority[entry.activity] > priority[state]) {
      state = entry.activity;
      agent = name;
    } else if (entry.activity === state) {
      agent ??= name;
    }
  }
  return { state, agent };
}

export function tabLabel(tab: Tab_Serialize) {
  if (tab.kind !== "terminal") return tab.title;
  return (
    tab.customTitle ||
    (tab.cwd
      ? (tab.cwd.split(/[\\/]/).filter(Boolean).at(-1) ?? "/")
      : tab.title)
  );
}

function brand(name: string | null) {
  const value = name?.toLowerCase() ?? "";
  if (value.includes("claude")) return ClaudeIcon;
  if (value.includes("gemini")) return GoogleGeminiIcon;
  if (value.includes("opencode")) return CodeIcon;
  if (value.includes("grok")) return Grok02Icon;
  if (/codex|gpt|openai/.test(value)) return ChatGptIcon;
  return value ? AiBrowserIcon : ComputerTerminal02Icon;
}

export function TabIcon(props: { tab: Tab_Serialize; agents?: TabAgents }) {
  const status = createMemo(
    () =>
      props.tab.kind === "terminal" && !props.tab.private
        ? tabActivity(props.agents, props.tab)
        : undefined,
    { equals: (a, b) => a?.state === b?.state && a?.agent === b?.agent },
  );
  const icon = () => {
    switch (props.tab.kind) {
      case "preview":
        return Globe02Icon;
      case "git-history":
        return Clock01Icon;
      case "terminal":
        if (props.tab.private) return IncognitoIcon;
        if (status()?.state === "attention") return Message02Icon;
        if (status()?.state === "finished") return CheckmarkCircle01Icon;
        return ComputerTerminal02Icon;
      default:
        return GitCompareIcon;
    }
  };
  return (
    <Switch
      fallback={
        <span
          class="inline-flex shrink-0"
          role="img"
          aria-label={
            status()?.state === "attention"
              ? "Agent needs attention"
              : status()?.state === "finished"
                ? "Agent finished"
                : undefined
          }
        >
          <Icon icon={icon()} size={14} strokeWidth={2} class="shrink-0" />
        </span>
      }
    >
      <Match
        when={props.tab.kind === "editor" || props.tab.kind === "markdown"}
      >
        <FileIcon
          name={
            props.tab.kind === "editor" && props.tab.overrideLanguage
              ? `dummy.${props.tab.overrideLanguage}`
              : props.tab.title
          }
          class="size-3.5 shrink-0 object-contain"
        />
      </Match>
      <Match
        when={
          status()?.agent &&
          (status()?.state === "working" || status()?.state === "idle")
        }
      >
        <AgentGlyph agent={status()?.agent ?? ""} size={14} />
      </Match>
    </Switch>
  );
}

export function AgentGlyph(props: {
  agent: string;
  size: number;
  class?: string;
}) {
  const name = () => props.agent.toLowerCase();
  return (
    <Switch
      fallback={
        <Icon
          icon={brand(props.agent)}
          size={props.size}
          strokeWidth={1.75}
          class={["shrink-0", props.class]}
        />
      }
    >
      <Match when={name() === "pi"}>
        <svg
          aria-hidden="true"
          width={props.size}
          height={props.size}
          viewBox="0 0 800 800"
          class={["shrink-0", props.class]}
        >
          <path
            fill="currentColor"
            fill-rule="evenodd"
            d="M165.29 165.29H517.36V400H400V634.72H282.65V400H165.29ZM282.65 282.65V400H400V282.65Z"
          />
          <path fill="currentColor" d="M517.36 400H634.72V634.72H517.36Z" />
        </svg>
      </Match>
      <Match when={name().includes("terax")}>
        <img
          src="/logo.png"
          alt=""
          width={props.size}
          height={props.size}
          class={["shrink-0", props.class]}
        />
      </Match>
    </Switch>
  );
}
