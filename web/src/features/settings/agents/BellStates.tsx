import { commands } from "@/core/commands";
import { displayAgent } from "@/features/agents";
import "@/features/agents/mark.css";
import { AgentMark } from "@/features/header/AgentMark";
import { createSignal, For, Show } from "solid-js";
import { createAgentSetup } from "./setup";
import { agentView } from "./state";

/**
 * What Claude Code or Codex still needs, for the bell menu. Nothing while all
 * is well. Settings changes it.
 */
export function BellStates() {
  const [error, setError] = createSignal("");
  const agents = (["claude", "codex"] as const).map((agent) => ({
    agent,
    setup: createAgentSetup(agent),
  }));
  const open = () =>
    agents.flatMap(({ agent, setup }) => {
      const view = agentView(setup.current(), setup.error(), agent);
      return view.tone === "attention" || view.state === "ready"
        ? [{ agent, text: view.text }]
        : [];
    });
  return (
    <Show when={open().length}>
      <section class="border-t border-border p-2" aria-label="Agent setup">
        <For each={open()} keyed={(row) => row.agent}>
          {(row) => (
            <button
              type="button"
              title="Open agent settings"
              onClick={() =>
                void commands
                  .openSettingsWindow("agents")
                  .catch((e) => setError(String(e)))
              }
              class="flex w-full items-center gap-2 rounded-md px-2 py-1 text-left text-muted-foreground hover:bg-accent hover:text-foreground"
            >
              <span class="agent-mark" data-agent={row().agent}>
                <AgentMark agent={row().agent} size={16} />
              </span>
              <span class="shrink-0 text-[12px]">
                {displayAgent(row().agent)}
              </span>
              <span
                role="status"
                class="min-w-0 flex-1 truncate text-right text-[11px]"
              >
                {row().text}
              </span>
            </button>
          )}
        </For>
        <Show when={error()}>
          <p role="alert" class="px-2 py-1 text-xs text-destructive">
            {error()}
          </p>
        </Show>
      </section>
    </Show>
  );
}
