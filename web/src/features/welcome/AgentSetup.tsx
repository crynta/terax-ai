import { cn } from "@/core/utils";
import { displayAgent } from "@/features/agents";
import "@/features/agents/mark.css";
import { AgentMark } from "@/features/header/AgentMark";
import { Changes } from "@/features/settings/agents/Changes";
import { CopyCommand } from "@/features/settings/agents/CopyCommand";
import { INSTALL } from "@/features/settings/agents/install";
import { Sessions } from "@/features/settings/agents/Sessions";
import {
  type AgentSetup,
  createAgentSetup,
} from "@/features/settings/agents/setup";
import { SettingsError } from "@/features/settings/form";
import { Button, buttonVariants } from "@/ui/button";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@/ui/collapsible";
import { Icon } from "@/ui/Icon";
import { Spinner } from "@/ui/spinner";
import { CheckmarkCircle02Icon, ChevronDown } from "@hugeicons/core-free-icons";
import { createMemo, createSignal, For, Match, Show, Switch } from "solid-js";
import { type WelcomeRow, welcomeRow, welcomeTitle } from "./state";

/** Claude Code and Codex as the engine sees them, and what can be done here. */
export function createAgents(focus: () => void) {
  const [working, setWorking] = createSignal(false);
  const agents = (["claude", "codex"] as const).map((agent) => {
    const setup = createAgentSetup(agent);
    const [applied, setApplied] = createSignal(false);
    const row = createMemo(() =>
      welcomeRow(agent, setup.current(), setup.error(), applied()),
    );
    return { agent, setup, row, setApplied };
  });
  const rows = () => agents.map(({ row }) => row());
  const open = () => agents.filter(({ row }) => row().open);
  return {
    agents,
    rows,
    open,
    working,
    title: () => welcomeTitle(rows()),
    checking: () => rows().some((row) => row.checking),
    bare: () => rows().every((row) => row.command === "install"),
    async apply() {
      const shown = open().map((agent) => ({
        ...agent,
        revision: agent.setup.current()?.revision,
      }));
      setWorking(true);
      focus();
      for (const { setup, setApplied, revision } of shown)
        if (revision && (await setup.accept(revision))) setApplied(true);
      setWorking(false);
    },
  };
}

type Agents = ReturnType<typeof createAgents>;

export function AgentList(props: { of: Agents }) {
  const { agents, open, working, checking, bare } = props.of;
  return (
    <div class="divide-y divide-foreground/[0.07] rounded-2xl bg-foreground/[0.04]">
      <For each={agents}>
        {({ setup, row }) => (
          <Agent
            row={row()}
            setup={setup}
            working={working() && !!row().open}
            bare={bare()}
          />
        )}
      </For>
      <Show when={open().length || checking()}>
        <Collapsible disabled={!open().length}>
          <CollapsibleTrigger class="group flex h-11 w-full items-center justify-between rounded-b-2xl px-4 text-[12.5px] text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/30 focus-visible:ring-inset disabled:pointer-events-none disabled:opacity-50">
            Review changes
            <Icon
              icon={ChevronDown}
              size={14}
              strokeWidth={1.75}
              class="transition-transform group-data-[state=open]:rotate-180 motion-reduce:transition-none"
            />
          </CollapsibleTrigger>
          <CollapsibleContent class="terax-collapsible-content">
            <div class="flex flex-col gap-5 px-4 pt-1 pb-4">
              <For each={open()}>
                {({ agent, setup }) => (
                  <section
                    aria-label={`Changes for ${displayAgent(agent)}`}
                    class="flex flex-col gap-2.5"
                  >
                    <h3 class="text-[12.5px] font-medium">
                      {displayAgent(agent)}
                    </h3>
                    <Show when={setup.current()}>
                      {(plan) => <Changes agent={agent} plan={plan()} />}
                    </Show>
                  </section>
                )}
              </For>
            </div>
          </CollapsibleContent>
        </Collapsible>
      </Show>
    </div>
  );
}

/** Written on the press only. Afterwards there is nothing left but going on. */
export function AgentButtons(props: {
  of: Agents;
  /** Another page follows. */
  more?: boolean;
  onDone: () => void;
}) {
  const { rows, open, working, checking, apply } = props.of;
  return (
    <Show
      when={open().length || checking()}
      fallback={
        <Button onClick={props.onDone}>
          {!props.more && rows().some((row) => row.done) ? "Done" : "Continue"}
        </Button>
      }
    >
      <Button variant="ghost" onClick={props.onDone}>
        Later
      </Button>
      <Button disabled={working() || checking()} onClick={() => void apply()}>
        Set up
      </Button>
    </Show>
  );
}

function Agent(props: {
  row: WelcomeRow;
  setup: AgentSetup;
  working: boolean;
  /** No agent is here, so the commands are what matters. */
  bare: boolean;
}) {
  const name = () => displayAgent(props.row.agent);
  const [opened, setOpened] = createSignal<boolean>();
  const [looking, setLooking] = createSignal(false);
  const sessions = () =>
    props.row.checking ? [] : (props.setup.status()?.sessions ?? []);
  const look = async () => {
    setLooking(true);
    await props.setup.load();
    setLooking(false);
  };
  return (
    <Collapsible
      open={!!props.row.command && (opened() ?? props.bare)}
      onOpenChange={setOpened}
    >
      <div class="flex min-h-16 items-center gap-3 px-4 py-3">
        <span
          class="agent-mark grid size-9 shrink-0 place-items-center rounded-xl bg-foreground/[0.06] [&_svg]:size-5!"
          data-agent={props.row.agent}
        >
          <AgentMark agent={props.row.agent} size={20} />
        </span>
        <div class="min-w-0 flex-1">
          <h3 class="truncate text-[13.5px] font-medium">{name()}</h3>
          <p role="status" class="text-[12px] text-muted-foreground">
            {props.row.text}
          </p>
        </div>
        <Switch>
          <Match when={props.working || props.row.checking || looking()}>
            <Spinner class="mr-0.5 text-muted-foreground" />
          </Match>
          <Match when={props.row.done}>
            <Icon
              icon={CheckmarkCircle02Icon}
              size={18}
              strokeWidth={1.75}
              class="mr-px shrink-0 text-emerald-600 duration-200 motion-safe:animate-in motion-safe:fade-in-0 motion-safe:zoom-in-75 dark:text-emerald-500"
            />
          </Match>
          <Match when={props.row.command && !props.bare}>
            <CollapsibleTrigger
              aria-label={`${props.row.command === "update" ? "Update" : "Install"} ${name()}`}
              class={cn(buttonVariants({ variant: "outline", size: "xs" }))}
            >
              {props.row.command === "update" ? "Update" : "Install"}
            </CollapsibleTrigger>
          </Match>
          <Match when={props.row.retry}>
            <Button
              variant="outline"
              size="xs"
              aria-label={`Try ${name()} again`}
              onClick={() => void look()}
            >
              Try again
            </Button>
          </Match>
        </Switch>
      </div>
      <CollapsibleContent class="terax-collapsible-content">
        <div class="pr-4 pb-4 pl-16">
          <Show when={props.row.command}>
            {(command) => (
              <CopyCommand command={INSTALL[props.row.agent][command()]} />
            )}
          </Show>
        </div>
      </CollapsibleContent>
      <Show when={props.row.problem}>
        {(problem) => (
          <div class="-mt-1 pr-4 pb-3.5 pl-16">
            <SettingsError message={problem()} />
          </div>
        )}
      </Show>
      <Show when={sessions().length}>
        <div class="-mt-1 pr-4 pb-4 pl-16">
          <Sessions agent={props.row.agent} sessions={sessions()} />
        </div>
      </Show>
    </Collapsible>
  );
}
