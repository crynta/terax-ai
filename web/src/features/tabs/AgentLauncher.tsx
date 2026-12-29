import { type AgentLaunchCommands, commands as native } from "@/core/commands";
import { errorText } from "@/core/errorText";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Input } from "@/ui/input";
import { toast } from "@/ui/toast";
import {
  ArrowLeft01Icon,
  PlayIcon,
  Refresh01Icon,
} from "@hugeicons/core-free-icons";
import {
  AGENT_LAUNCHERS,
  type AgentInstanceCount,
  type AgentLauncherId,
  type AgentLaunchRequest,
  DEFAULT_AGENT_LAUNCH_COMMANDS,
  findAgentLauncher,
  validateAgentLaunchCommand,
} from "@/features/agents";
import {
  createSignal,
  createUniqueId,
  For,
  onCleanup,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import { AgentGlyph } from "./tabPresentation";
import { workspaceAction } from "./workspaceAction";

const counts = [1, 2, 3, 4] as const;

export function AgentLauncher(props: {
  spaceId: string;
  cardId?: number;
  cwd?: string | null;
  instances?: AgentInstanceCount;
  commands?: AgentLaunchCommands;
  onBack?(): void;
  onLaunched(tabId: number, request: AgentLaunchRequest, spaceId: string): void;
}) {
  const inputId = createUniqueId();
  const [agent, setAgent] = createSignal<AgentLauncherId>("claude");
  const [instances, setInstances] = createSignal<AgentInstanceCount>(
    untrack(() => props.instances ?? 2),
  );
  const [drafts, setDrafts] = createSignal<Partial<AgentLaunchCommands>>({});
  const [pending, setPending] = createSignal(false);
  let launching = false;
  let disposed = false;
  onCleanup(() => {
    disposed = true;
  });
  let writes: Promise<void> = Promise.resolve();
  const launcher = () => findAgentLauncher(agent());
  const value = () =>
    drafts()[agent()] ?? props.commands?.[agent()] ?? launcher().defaultCommand;
  const validation = () => validateAgentLaunchCommand(value());
  const [missing, setMissing] = createSignal<readonly AgentLauncherId[]>([]);
  onSettled(() => {
    for (const { id } of AGENT_LAUNCHERS)
      void native
        .lspDetect(id)
        .then((path) => {
          if (!path && !disposed) setMissing((ids) => [...ids, id]);
        })
        .catch(() => {});
  });
  // An alias or a full path of one's own is not looked up.
  const notFound = () =>
    missing().includes(agent()) && value() === launcher().defaultCommand;
  const hint = () => {
    const result = validation();
    if (!result.ok) return result.error;
    return notFound()
      ? `${launcher().label} was not found on this computer.`
      : "Aliases and flags are supported.";
  };
  const changed: Partial<AgentLaunchCommands> = {};

  function edit(id: AgentLauncherId, command: string) {
    setDrafts((current) => ({ ...current, [id]: command }));
  }

  function commit(id: AgentLauncherId, value: string) {
    const verified = validateAgentLaunchCommand(value);
    if (!verified.ok || !props.commands) return;
    edit(id, verified.command);
    if ((changed[id] ?? props.commands[id]) === verified.command) return;
    changed[id] = verified.command;
    const edits = { ...changed };
    writes = writes.then(async () => {
      try {
        await native.settingsUpdate(
          {
            agentLaunchCommands: {
              ...(props.commands ?? DEFAULT_AGENT_LAUNCH_COMMANDS),
              ...edits,
            },
          },
          null,
        );
      } catch (error) {
        if (changed[id] === verified.command) delete changed[id];
        toast.error("Could not save the agent command", {
          description: errorText(error),
        });
      }
    });
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    const verified = validation();
    if (launching || !props.commands || !verified.ok) return;
    const selected = launcher();
    const count = instances();
    const { spaceId, cwd, cardId, onLaunched } = props;
    commit(selected.id, value());
    launching = true;
    setPending(true);
    try {
      await writes;
      const tab = {
        kind: "agentGroup" as const,
        title: count === 1 ? selected.label : `${selected.label} × ${count}`,
        instances: count,
        cwd,
      };
      const id = await workspaceAction(
        cardId === undefined
          ? { kind: "openTab", spaceId, activate: true, tab }
          : { kind: "openInCard", tabId: cardId, tab },
      );
      if (id != null)
        onLaunched(
          id,
          {
            agent: selected.id,
            command: verified.command,
            instances: count,
          },
          spaceId,
        );
    } finally {
      launching = false;
      if (!disposed) setPending(false);
    }
  }

  const unavailable = () => !props.commands || pending();

  return (
    <form
      class="animate-in fade-in-0 slide-in-from-right-2 duration-150"
      onSubmit={submit}
    >
      <Show when={props.onBack}>
        <div class="mb-1.5 flex h-8 items-center gap-1.5 border-b border-border/60 px-1 pb-1.5">
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            class="rounded-md text-muted-foreground"
            onClick={props.onBack}
            aria-label="Back to new tab menu"
          >
            <Icon icon={ArrowLeft01Icon} size={14} strokeWidth={1.75} />
          </Button>
          <div class="text-[13px] font-medium text-foreground">
            Launch agents
          </div>
        </div>
      </Show>
      <div class="grid grid-cols-2 gap-1">
        <For each={AGENT_LAUNCHERS}>
          {(option) => (
            <button
              type="button"
              disabled={unavailable()}
              aria-pressed={option.id === agent() ? "true" : "false"}
              onClick={() => {
                commit(agent(), value());
                setAgent(option.id);
              }}
              class={[
                "flex min-w-0 items-center gap-2 rounded-xl border px-2.5 py-2 text-left transition-colors outline-none focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/25 disabled:pointer-events-none disabled:opacity-50",
                option.id === agent()
                  ? "border-primary/35 bg-primary/10 text-foreground"
                  : "border-transparent bg-foreground/[0.035] text-muted-foreground hover:bg-accent hover:text-foreground",
              ]}
            >
              <AgentGlyph
                agent={option.id}
                size={16}
                class={
                  option.id === agent()
                    ? "text-primary"
                    : "text-muted-foreground"
                }
              />
              <span
                class={[
                  "truncate text-xs font-medium",
                  missing().includes(option.id) && "opacity-55",
                ]}
              >
                {option.label}
              </span>
            </button>
          )}
        </For>
      </div>

      <fieldset class="mt-3" disabled={unavailable()}>
        <legend class="mb-1.5 text-[11px] font-medium text-muted-foreground">
          How many
        </legend>
        <div class="grid grid-cols-4 gap-1">
          <For each={counts}>
            {(count) => (
              <button
                type="button"
                aria-label={`${count} ${count === 1 ? "instance" : "instances"}`}
                aria-pressed={count === instances() ? "true" : "false"}
                onClick={() => setInstances(count)}
                class={[
                  "flex h-9 items-center justify-center gap-1.5 rounded-xl border text-xs font-medium transition-colors outline-none focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/25 disabled:pointer-events-none disabled:opacity-50",
                  instances() === count
                    ? "border-primary/35 bg-primary/10 text-foreground"
                    : "border-border/60 bg-background/30 text-muted-foreground hover:bg-accent hover:text-foreground",
                ]}
              >
                <PaneGlyph count={count} />
                {count}
              </button>
            )}
          </For>
        </div>
      </fieldset>

      <div class="mt-3">
        <div class="mb-1.5 flex items-center">
          <label
            for={inputId}
            class="text-[11px] font-medium text-muted-foreground"
          >
            Start command
          </label>
          <button
            type="button"
            onClick={() => commit(agent(), launcher().defaultCommand)}
            disabled={unavailable() || value() === launcher().defaultCommand}
            class="ml-auto flex items-center gap-1 rounded-md px-1 text-[11px] text-muted-foreground transition-colors outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-40"
            title={`Reset to ${launcher().defaultCommand}`}
          >
            <Icon icon={Refresh01Icon} size={11} strokeWidth={1.75} />
            Reset
          </button>
        </div>
        <Input
          id={inputId}
          disabled={unavailable()}
          value={value()}
          spellcheck="false"
          autocapitalize="off"
          autocorrect="off"
          aria-invalid={validation().ok ? "false" : "true"}
          onInput={(event) => edit(agent(), event.currentTarget.value)}
          onBlur={(event) => commit(agent(), event.currentTarget.value)}
          class="h-8 rounded-xl bg-input/40 px-2.5 font-mono text-xs"
          placeholder={launcher().defaultCommand}
        />
        <div
          class={[
            "mt-1 min-h-4 text-[11px]",
            !validation().ok
              ? "text-destructive"
              : notFound()
                ? "text-amber-700 dark:text-amber-400"
                : "text-muted-foreground",
          ]}
        >
          {hint()}
        </div>
      </div>

      <Button
        type="submit"
        size="sm"
        class="mt-1 w-full rounded-xl"
        disabled={unavailable() || !validation().ok}
      >
        <Icon icon={PlayIcon} size={13} strokeWidth={2} />
        Launch {instances()} {instances() === 1 ? "agent" : "agents"}
      </Button>
    </form>
  );
}

function PaneGlyph(props: { count: AgentInstanceCount }) {
  return (
    <span
      aria-hidden="true"
      class={[
        "grid size-3 gap-px rounded-[2px] border border-current/50 p-px",
        props.count > 1 ? "grid-cols-2" : "grid-cols-1",
        props.count > 2 && "grid-rows-2",
      ]}
    >
      <For each={counts.slice(0, props.count)}>
        {(cell) => (
          <span
            class={[
              "rounded-[1px] bg-current opacity-75",
              props.count === 3 && cell === 1 && "row-span-2",
            ]}
          />
        )}
      </For>
    </span>
  );
}
