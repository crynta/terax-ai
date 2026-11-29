import { commands } from "@/core/commands";
import { AgentMark } from "@/features/header/AgentMark";
import { Icon } from "@/ui/Icon";
import {
  ArrowDown01Icon,
  ArrowUp01Icon,
  CheckmarkCircle02Icon,
  Loading03Icon,
  Notification03Icon,
} from "@hugeicons/core-free-icons";
import { displayAgent } from "@shared/modules/agents/lib/format";
import { createSignal, For, onSettled, Show } from "solid-js";

const agents = ["claude", "codex", "gemini", "pi"] as const;

export function AgentAlerts() {
  const [open, setOpen] = createSignal(false);
  const [enabled, setEnabled] = createSignal<ReadonlySet<string>>(new Set());
  const [installing, setInstalling] = createSignal<string>();
  const [error, setError] = createSignal("");

  const markEnabled = (agent: string) =>
    setEnabled((current) => new Set([...current, agent]));
  onSettled(() => {
    let active = true;
    for (const agent of agents) {
      void commands
        .agentHooksStatus(agent)
        .then((ready) => {
          if (active && ready) markEnabled(agent);
        })
        .catch(console.error);
    }
    return () => {
      active = false;
    };
  });

  const enable = async (agent: string) => {
    setInstalling(agent);
    setError("");
    try {
      await commands.agentEnableHooks(agent);
      markEnabled(agent);
    } catch (error) {
      setError(String(error));
    } finally {
      setInstalling(undefined);
    }
  };

  return (
    <div class="border-t border-border/60 p-1">
      <button
        type="button"
        aria-expanded={open() ? "true" : "false"}
        onClick={() => setOpen((previous) => !previous)}
        class="flex w-full items-center gap-1.5 rounded-md px-2 py-1 text-[10px] font-medium uppercase tracking-wide text-muted-foreground/70 transition-colors hover:text-foreground"
      >
        <Icon icon={Notification03Icon} size={11} strokeWidth={2} />
        Agent alerts
        <span class="ml-auto flex items-center gap-1.5 normal-case tracking-normal">
          <Show when={enabled().size}>
            <span class="text-[10px] text-muted-foreground/60">
              {enabled().size} on
            </span>
          </Show>
          <Icon
            icon={open() ? ArrowUp01Icon : ArrowDown01Icon}
            size={13}
            strokeWidth={2}
          />
        </span>
      </button>
      <Show when={open()}>
        <For each={agents}>
          {(agent) => (
            <div class="flex items-center gap-2 px-2 py-1">
              <AgentMark agent={agent} size={14} />
              <span class="flex-1 truncate text-[12px] text-muted-foreground">
                {displayAgent(agent)}
              </span>
              <Show
                when={enabled().has(agent)}
                fallback={
                  <button
                    type="button"
                    onClick={() => void enable(agent)}
                    disabled={installing() !== undefined}
                    aria-label={`Enable ${displayAgent(agent)} alerts`}
                    class="flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[11px] text-muted-foreground transition-colors hover:bg-accent hover:text-foreground disabled:opacity-60"
                  >
                    <Show when={installing() === agent}>
                      <Icon
                        icon={Loading03Icon}
                        size={12}
                        strokeWidth={1.75}
                        class="animate-spin"
                      />
                    </Show>
                    {installing() === agent ? "Enabling" : "Enable"}
                  </button>
                }
              >
                <span class="flex items-center gap-1 text-[11px] font-medium text-primary">
                  <Icon
                    icon={CheckmarkCircle02Icon}
                    size={13}
                    strokeWidth={1.75}
                  />{" "}
                  enabled
                </span>
              </Show>
            </div>
          )}
        </For>
        <Show when={error()}>
          <p role="alert" class="px-2 py-1 text-xs text-destructive">
            {error()}
          </p>
        </Show>
      </Show>
    </div>
  );
}
