import {
  commands,
  type SettingsSnapshot_Serialize,
  type Tab_Serialize,
} from "@/core/commands";
import { commands as setup } from "@/core/settingsBindings";
import { useTopic } from "@/core/state";
import {
  activePane,
  type Agents,
  elapsed,
  type Terminals,
} from "@/features/agents/lib/agentList";
import {
  type FoundTopic,
  foundSessions,
} from "@/features/agents/lib/foundSessions";
import {
  contextDetail,
  contextText,
  effortName,
  limitsOf,
  limitTitle,
  type Limits,
  LOW,
  modelName,
  percent,
  resetText,
  startedAgain,
  TIGHT,
  tightest,
  windowMark,
  windowName,
} from "@/features/agents/lib/usage";
import { AgentMark } from "@/features/header/AgentMark";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Popover } from "@/ui/Popover";
import { Refresh01Icon } from "@hugeicons/core-free-icons";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onCleanup,
  onSettled,
  Show,
} from "solid-js";
import { askedUsage, askOldUsage, askUsage, latest } from "./lib/askedUsage";
import { shortAgent } from "./lib/format";
import "./mark.css";
import "./usage.css";

const PROVIDERS = ["claude", "codex"];
/** What the files say comes first, and passing through a tab asks nobody. */
const SETTLED = 1000;
const known = (agent?: string) => !!agent && PROVIDERS.includes(agent);

const Mark = (props: { agent: string }) => (
  <span class="agent-mark" data-agent={props.agent}>
    <AgentMark agent={props.agent} size={14} />
  </span>
);

/** A filled ring. The number beside it says the same. */
function Ring(props: { value: number }) {
  return (
    <svg viewBox="0 0 16 16" class="usage-ring" aria-hidden="true">
      <circle cx="8" cy="8" r="6.5" />
      <Show when={props.value > 0}>
        <circle
          cx="8"
          cy="8"
          r="6.5"
          pathLength="100"
          stroke-dasharray={`${props.value} 100`}
        />
      </Show>
    </svg>
  );
}

function Bar(props: { label: string; value?: number; note: string }) {
  const value = () => props.value ?? 0;
  return (
    <div class="usage-bar" data-tight={value() >= LOW ? "" : undefined}>
      <span>{props.label}</span>
      <small>{props.note}</small>
      <b>{props.value === undefined ? "–" : `${Math.round(value())}%`}</b>
      <div
        role="progressbar"
        aria-label={props.label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={
          props.value === undefined ? undefined : Math.round(value())
        }
      >
        <i style={{ width: `${Math.min(100, value())}%` }} />
      </div>
    </div>
  );
}

/** Model, context and limits of the session in front of the person. */
export function UsageChip(props: {
  tabs?: readonly Tab_Serialize[];
  activeTabId?: number | null;
}) {
  const terminals = useTopic("agents") as { value?: Terminals };
  const agents = useTopic("orchestration:agents") as { value?: Agents };
  const key = createMemo(() => {
    const all = terminals.value ?? {};
    const focused = activePane({
      agents: {},
      terminals: all,
      tabs: props.tabs,
      activeTabId: props.activeTabId,
    });
    return Object.keys(all).find(
      (key) => known(all[key].session?.agent) && focused(key),
    );
  });
  return (
    <Show when={key()}>
      {(key) => (
        <Meter
          agent={terminals.value?.[key()]?.session?.agent ?? ""}
          ptyId={terminals.value?.[key()]?.ptyId}
          managed={Object.values(agents.value ?? {}).find(
            ({ surface, observed }) =>
              surface.kind === "pane" &&
              observed.kind === "live" &&
              String(surface.ptyId) === key(),
          )}
        />
      )}
    </Show>
  );
}

function Meter(props: {
  agent: string;
  ptyId?: number | null;
  managed?: Agents[string];
}) {
  const found = useTopic("agents:found") as { value?: FoundTopic };
  // The numbers come from files, which are read only while somebody looks.
  const watch = (on: boolean) => void foundSessions.watch(on).catch(() => {});
  watch(true);
  onCleanup(() => watch(false));
  const [now, setNow] = createSignal(Date.now());
  const timer = setInterval(() => setNow(Date.now()), 6e4);
  onCleanup(() => clearInterval(timer));

  const pane = () => found.value?.panes?.find((p) => p.ptyId === props.ptyId);
  const context = () => {
    const usage = props.managed?.usage;
    return usage?.contextTokens != null
      ? { tokens: usage.contextTokens, window: usage.contextWindow }
      : pane()?.context;
  };
  const model = () => modelName(pane()?.model ?? props.managed?.model);
  const effort = () => effortName(pane()?.effort ?? props.managed?.effort);
  const settings = useTopic("settings") as {
    value?: SettingsSnapshot_Serialize;
  };
  const wanted = (provider: string) =>
    provider !== "claude" || settings.value?.claudeUsageLimits !== false;
  const of = (provider: string) =>
    wanted(provider)
      ? limitsOf(latest(found.value?.limits, provider, now()), provider)
      : [];
  const mine = () => of(props.agent);
  const others = () => PROVIDERS.filter((agent) => agent !== props.agent);
  createEffect(
    () => props.agent,
    (agent) => {
      const timer = setTimeout(() => {
        if (wanted(agent)) askOldUsage(agent, of(agent));
      }, SETTLED);
      return () => clearTimeout(timer);
    },
  );
  const look = () => {
    if (wanted(props.agent)) askOldUsage(props.agent, mine());
    for (const agent of others())
      if (of(agent).length) askOldUsage(agent, of(agent));
  };
  const first = () => tightest(mine(), now()) ?? mine()[0]?.windows[0];
  const again = (window: Parameters<typeof startedAgain>[0]) =>
    startedAgain(window, now());
  const full = () => percent(context());
  const spoken = () =>
    [
      `${shortAgent(props.agent)} usage`,
      [model(), effort()].filter(Boolean).join(" "),
      context() && `context ${contextText(context())}`,
      ...(mine()[0]?.windows ?? []).map(
        (window) =>
          `${windowName(window.minutes)} limit ${again(window) ? "started again" : `${Math.round(window.usedPercent)}% used`}`,
      ),
    ]
      .filter(Boolean)
      .join(", ");
  return (
    <Popover
      label="Usage"
      side="top"
      align="end"
      offset={8}
      class="usage-card"
      onOpen={look}
      trigger={(trigger) => (
        <button
          type="button"
          class="usage-chip"
          aria-label={spoken()}
          aria-haspopup="dialog"
          aria-expanded={trigger.open() ? "true" : "false"}
          aria-controls={trigger.id}
          onClick={trigger.toggle}
        >
          <span class="usage-part">
            <Mark agent={props.agent} />
            <span class="usage-model">
              {model() || shortAgent(props.agent)}
            </span>
          </span>
          <Show when={context()}>
            {(context) => (
              <span
                class="usage-part"
                data-tight={(full() ?? 0) >= TIGHT ? "" : undefined}
              >
                <Show when={full() !== undefined}>
                  <Ring value={full() ?? 0} />
                </Show>
                <b>{contextText(context())}</b>
              </span>
            )}
          </Show>
          <For each={mine()[0]?.windows ?? []} keyed={(w) => w.minutes}>
            {(limit) => (
              <span
                class="usage-part"
                data-tight={
                  !again(limit()) && limit().usedPercent >= LOW ? "" : undefined
                }
                data-more={
                  limit().minutes === first()?.minutes ? undefined : ""
                }
              >
                {windowMark(limit().minutes)}
                <b>
                  {again(limit()) ? "–" : `${Math.round(limit().usedPercent)}%`}
                </b>
              </span>
            )}
          </For>
        </button>
      )}
    >
      {(close) => (
        <>
          <Show when={model() || context()}>
            <section>
              <h3>
                <Mark agent={props.agent} />
                {model() || shortAgent(props.agent)}
                <Show when={effort()}>
                  <span>{effort()}</span>
                </Show>
              </h3>
              <Show when={context()}>
                {(context) => (
                  <Show
                    when={full() !== undefined}
                    fallback={<p>Context: {contextDetail(context())}</p>}
                  >
                    <Bar
                      label="Context"
                      value={full() ?? 0}
                      note={contextDetail(context()).replace(" tokens", "")}
                    />
                  </Show>
                )}
              </Show>
            </section>
          </Show>
          <Show when={wanted(props.agent)}>
            <LimitsOf
              agent={props.agent}
              limits={mine()}
              now={now()}
              close={close}
            />
          </Show>
          <For each={others().filter((agent) => of(agent).length)}>
            {(agent) => (
              <LimitsOf agent={agent} limits={of(agent)} now={now()} />
            )}
          </For>
        </>
      )}
    </Popover>
  );
}

/** The limits of one account. The first of them carries the button. */
function LimitsOf(props: {
  agent: string;
  limits: readonly Limits[];
  now: number;
  close?(): void;
}) {
  const asked = () => askedUsage(props.agent);
  const said = (limits?: Limits) => {
    if (asked().failed) return "Not refreshed";
    if (!limits) return "";
    const age = elapsed(limits.at, props.now);
    return age ? `${age} ago` : "just now";
  };
  const Head = (head: { title: string; limits?: Limits; main: boolean }) => (
    <h3>
      <Mark agent={props.agent} />
      {head.title}
      <span class="usage-asked">
        <Show
          when={
            !head.limits &&
            asked().failed &&
            props.agent === "claude" &&
            props.close
          }
          fallback={<span role="status">{said(head.limits)}</span>}
        >
          {(close) => <LimitsOffer close={close()} />}
        </Show>
        <Show when={head.main}>
          <Button
            type="button"
            size="icon-xs"
            variant="ghost"
            aria-label={`Refresh ${shortAgent(props.agent)} limits`}
            title="Refresh"
            aria-disabled={asked().asking ? "true" : undefined}
            onClick={() => void askUsage(props.agent)}
          >
            <Icon
              icon={Refresh01Icon}
              strokeWidth={1.75}
              class={asked().asking ? "animate-spin" : undefined}
            />
          </Button>
        </Show>
      </span>
    </h3>
  );
  return (
    <For
      each={props.limits}
      keyed={(limits) => limits.id}
      fallback={
        <Show when={asked().at}>
          <section>
            <Head title={`${shortAgent(props.agent)} limits`} main />
          </section>
        </Show>
      }
    >
      {(limits, index) => (
        <section>
          <Head
            title={`${limitTitle(limits())} limits`}
            limits={limits()}
            main={index() === 0}
          />
          <For each={limits().windows} keyed={(limit) => limit.minutes}>
            {(limit) => {
              const again = () => startedAgain(limit(), props.now);
              const resets = () => {
                const at = limit().resetsAt;
                return at == null
                  ? ""
                  : `${again() ? "Reset" : "Resets"} ${resetText(at, props.now)}`;
              };
              return (
                <Bar
                  label={windowName(limit().minutes)}
                  value={again() ? undefined : limit().usedPercent}
                  note={resets()}
                />
              );
            }}
          </For>
        </section>
      )}
    </For>
  );
}

/**
 * A Claude that does not answer still tells its limits to a status line. This
 * leads to the review of that one change, unless the person has a line.
 */
function LimitsOffer(props: { close(): void }) {
  const [missing, setMissing] = createSignal(false);
  onSettled(() => {
    setup.settingsClaudeStatusLine(null).then(
      (state) => setMissing(state === "off"),
      () => {},
    );
  });
  return (
    <Show when={missing()} fallback={<span role="status">Not refreshed</span>}>
      <Button
        type="button"
        size="xs"
        variant="secondary"
        onClick={() => {
          props.close();
          void commands.openSettingsWindow("agents/limits").catch(() => {});
        }}
      >
        Turn on
      </Button>
    </Show>
  );
}
