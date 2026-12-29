import {
  commands,
  type ConnectorStatus_Serialize,
  type OrchSummary_Serialize,
} from "@/core/commands";
import { IS_WINDOWS } from "@/core/platform";
import { useTopic } from "@/core/state";
import {
  AGENT_LAUNCHERS,
  type AgentLauncherId,
  displayAgent,
} from "@/features/agents";
import { Button } from "@/ui/button";
import { toast } from "@/ui/toast";
import {
  createMemo,
  createSignal,
  For,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import { AgentSetupRow } from "./AgentSetup";
import {
  AgentRow,
  AlertsLine,
  ProgramLine,
  StartCommandLine,
} from "./agents/AgentRow";
import { createAgentSetup } from "./agents/setup";
import { showWelcome } from "./showWelcome";
import { describeError, FactRow, SectionHeader, SettingGroup } from "./form";

const MAIN = ["claude", "codex"] as const;
const TOP = [...MAIN, "agy"] as const;
const OTHERS = AGENT_LAUNCHERS.filter(
  ({ id }) => !(TOP as readonly string[]).includes(id),
);

function usePath(agent: AgentLauncherId) {
  const [path, setPath] = createSignal<string | null>();
  onSettled(() => {
    let active = true;
    // People install agents in a terminal and come back.
    const look = () =>
      void commands
        .lspDetect(agent)
        .catch(() => null)
        .then((found) => {
          if (active) setPath(found);
        });
    look();
    window.addEventListener("focus", look);
    return () => {
      active = false;
      window.removeEventListener("focus", look);
    };
  });
  return path;
}

function OtherAgent(props: { agent: AgentLauncherId; path: string }) {
  const agent = untrack(() => props.agent);
  const hooks = AGENT_LAUNCHERS.some(
    (item) => item.id === agent && item.supportsHooks,
  );
  const [open, setOpen] = createSignal(false);
  const [alerts, setAlerts] = createSignal<boolean>();
  onSettled(() => {
    let active = true;
    if (hooks)
      void commands
        .agentHooksStatus(agent)
        .catch(() => false)
        .then((on) => {
          if (active) setAlerts(on);
        });
    return () => {
      active = false;
    };
  });
  const text = () =>
    alerts() === undefined
      ? "Installed"
      : alerts()
        ? "Installed, alerts on"
        : "Installed, alerts off";
  return (
    <AgentRow agent={agent} state={text()} open={open()} onOpen={setOpen}>
      <Show when={hooks}>
        <AlertsLine agent={agent} on={alerts()} changed={setAlerts} />
      </Show>
      <StartCommandLine agent={agent} />
      <ProgramLine path={props.path} />
    </AgentRow>
  );
}

function AntigravityRow(props: {
  path?: string | null;
  connector?: ConnectorStatus_Serialize;
}) {
  const [open, setOpen] = createSignal(false);
  const [alerts, setAlerts] = createSignal<boolean>();
  onSettled(() => {
    let active = true;
    void commands
      .agentHooksStatus("agy")
      .then((on) => active && setAlerts(on))
      .catch(() => active && setAlerts(false));
    return () => {
      active = false;
    };
  });
  const state = () => {
    const c = props.connector;
    if (c?.available) {
      return alerts()
        ? "Ready. Alerts on, works with other agents"
        : "Ready. Works with other agents";
    }
    if (props.path === null) return "Not installed";
    if (c?.reason?.message) return c.reason.message;
    if (props.path && !c) {
      return alerts() ? "Installed. Alerts on" : "Installed";
    }
    return "Checking";
  };
  const tone = () => {
    const c = props.connector;
    if (c?.available) return "good" as const;
    if (
      c?.reason &&
      !c.reason.message.startsWith("Checking") &&
      props.path !== null
    ) {
      return "attention" as const;
    }
    return undefined;
  };
  return (
    <AgentRow
      agent="agy"
      setting="agent.antigravity"
      version={props.connector?.version}
      state={state()}
      tone={tone()}
      open={open()}
      onOpen={setOpen}
    >
      <AlertsLine agent="agy" on={alerts()} changed={setAlerts} />
      <StartCommandLine agent="agy" />
      <Show when={props.path}>{(path) => <ProgramLine path={path()} />}</Show>
    </AgentRow>
  );
}

export function AgentsSection() {
  const summary = useTopic("orchestration:summary") as {
    readonly value?: OrchSummary_Serialize;
  };
  const main = MAIN.map((agent) => ({
    agent,
    setup: createAgentSetup(agent),
    path: usePath(agent),
  }));
  const agyPath = usePath("agy");
  const others = OTHERS.map(({ id }) => ({ id, path: usePath(id) }));
  const found = createMemo(() => others.filter(({ path }) => path()));
  const missing = createMemo(() =>
    others.filter(({ path }) => path() === null),
  );

  return (
    <div class="flex flex-col gap-6">
      <div class="flex items-center justify-between">
        <SectionHeader title="Agents" />
        <Button
          variant="outline"
          size="sm"
          onClick={() =>
            void showWelcome("agents").catch((e) =>
              toast.error(describeError(e)),
            )
          }
        >
          Set up agents
        </Button>
      </div>
      <SettingGroup>
        <For each={main}>
          {({ agent, setup, path }) => (
            <AgentSetupRow
              agent={agent}
              setup={setup}
              path={path()}
              connector={summary.value?.connectors.find(
                ({ kind }) => kind === agent,
              )}
            />
          )}
        </For>
        <AntigravityRow
          path={agyPath()}
          connector={summary.value?.connectors.find(
            ({ kind }) => kind === "antigravity",
          )}
        />
      </SettingGroup>

      <SettingGroup
        title="Other agents"
        setting="agent.others"
        bare={!found().length}
        note={
          missing().length
            ? `Not installed: ${missing()
                .map(({ id }) => displayAgent(id))
                .join(", ")}.`
            : found().length
              ? undefined
              : "Checking."
        }
      >
        <For each={found()}>
          {({ id, path }) => <OtherAgent agent={id} path={path() ?? ""} />}
        </For>
      </SettingGroup>

      <SettingGroup
        title="Worker permissions and limits"
        note={
          IS_WINDOWS
            ? "Workers require macOS or Linux."
            : "The agent that starts a worker can choose its model."
        }
      >
        <FactRow setting="workers.access">No network</FactRow>
        <FactRow setting="workers.prompts">You decide</FactRow>
        <FactRow
          setting="workers.limits"
          description="30 starts per hour. Workers can delegate one level further."
        >
          8 per project, 16 in all
        </FactRow>
      </SettingGroup>
    </div>
  );
}
