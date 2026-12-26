import type {
  Attention_Serialize,
  OrchAgent_Serialize,
  Tab_Serialize,
} from "@/core/commands";
import { useTopic } from "@/core/state";
import { ForYou } from "@/features/agents/ForYou";
import type { Terminals } from "@/features/agents/lib/agentList";
import {
  type FoundTopic,
  foundRows,
} from "@/features/agents/lib/foundSessions";
import { AgentMark } from "@/features/header/AgentMark";
import { createMemo, lazy, Loading, onSettled, Show } from "solid-js";
import type { Away } from "./NotificationBell";

const BellStates = lazy(() => import("@/features/settings/agents/BellStates"), {
  export: "BellStates",
});

function duration(ms: number) {
  const minutes = Math.round(ms / 6e4);
  const hours = Math.trunc(minutes / 60);
  return [hours && `${hours}h`, minutes % 60 && `${minutes % 60}m`]
    .filter(Boolean)
    .join(" ");
}

/** Everything that wants the person. Built only while it is open. */
export default function BellCard(props: {
  tabs?: readonly Tab_Serialize[];
  activeTabId?: number | null;
  away?: Away;
  onLand(tabId: number, leafId: number): Promise<unknown>;
  onOpenTab(tabId: number): void;
  onOpenFolder?(cwd: string): void;
  onClose(): void;
  /** Gives the bell what its shortcut does here, and takes it back at the end. */
  onReady?(go?: (session: string, opened?: boolean) => void): void;
}) {
  const agents = useTopic("orchestration:agents") as {
    value?: Record<string, OrchAgent_Serialize>;
  };
  const attention = useTopic("attention") as { value?: Attention_Serialize };
  const terminals = useTopic("agents") as { value?: Terminals };
  const topic = useTopic("agents:found") as { value?: FoundTopic };
  const found = createMemo(() =>
    Object.fromEntries(foundRows(topic.value).map((row) => [row.key, row])),
  );
  let card!: HTMLDivElement;
  /** To what a session asks, else to the first line, which it then opens. */
  const go = (session: string, opened = false) => {
    const root = card.querySelector<HTMLElement>("[data-for-you]") ?? card;
    const own =
      session &&
      root.querySelector<HTMLElement>(`[data-ask="${CSS.escape(session)}"]`);
    const line = (own || root).querySelector<HTMLElement>("[data-line]");
    const active = document.activeElement;
    if (own) (line ?? own).focus();
    else if (opened || !root.contains(active)) (line ?? root).focus();
    else
      (active?.closest("[data-line]") ?? line)?.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Enter", bubbles: true }),
      );
  };
  onSettled(() => {
    props.onReady?.(go);
    return () => props.onReady?.();
  });
  /** Coming back is worth a word only when something happened. */
  const away = () => {
    const { away } = props;
    return (
      away &&
      attention.value?.lines.some(
        ({ at, clauses }) =>
          at > away.since || clauses.some((clause) => clause.at > away.since),
      ) &&
      away
    );
  };
  return (
    <>
      <div ref={card} class="agents for-card">
        <Show when={away()}>
          {(away) => (
            <h2 class="for-return">
              While you were away <span>{duration(away().ms)}</span>
            </h2>
          )}
        </Show>
        <ForYou
          scanned={topic.value?.scanning === false}
          sources={{
            agents: agents.value ?? {},
            terminals: terminals.value ?? {},
            tabs: props.tabs,
            activeTabId: props.activeTabId,
            found: found(),
            projects: topic.value?.projects,
            panes: topic.value?.panes,
            agentProjects: topic.value?.agentProjects,
          }}
          renderIcon={(agent) => <AgentMark agent={agent} size={14} />}
          onLand={props.onLand}
          onOpenTab={props.onOpenTab}
          onOpenFolder={props.onOpenFolder}
          onOpened={props.onClose}
        />
      </div>
      <Loading>
        <BellStates />
      </Loading>
    </>
  );
}
