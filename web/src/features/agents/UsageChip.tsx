import {
  commands,
  type SettingsSnapshot_Serialize,
  type Tab_Serialize,
} from "@/core/commands";
import { commands as setup } from "@/core/settingsBindings";
import { useTopic } from "@/core/state";
import {
  type Agents,
  activePane,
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
  type Limits,
  LOW,
  limitsOf,
  limitTitle,
  modelName,
  percent,
  resetIn,
  resetText,
  startedAgain,
  TIGHT,
  tightest,
  windowName,
} from "@/features/agents/lib/usage";
import { AgentMark } from "@/features/header/AgentMark";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Popover } from "@/ui/Popover";
import { Refresh01Icon } from "@hugeicons/core-free-icons";
import type { JSX } from "@solidjs/web";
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

/**
 * One ring per limit window, the shortest outside: the account at a glance, as the
 * popover's bars say it in figures. A window that started again shows empty.
 */
function Rings(props: {
  agent: string;
  values: readonly number[];
  size: "s" | "l";
}) {
  const geometry = () =>
    props.size === "l"
      ? { box: 64, outer: 27, step: 10, width: 6 }
      : { box: 18, outer: 7.5, step: 4, width: 2 };
  return (
    <svg
      viewBox={`0 0 ${geometry().box} ${geometry().box}`}
      class="usage-rings"
      data-size={props.size}
      data-agent={props.agent}
      aria-hidden="true"
    >
      <For each={props.values.slice(0, 2)}>
        {(value, index) => {
          const r = () => geometry().outer - index() * geometry().step;
          const c = () => geometry().box / 2;
          return (
            <g
              data-inner={index() > 0 ? "" : undefined}
              stroke-width={geometry().width}
            >
              <circle cx={c()} cy={c()} r={r()} />
              <Show when={value > 0}>
                <circle
                  cx={c()}
                  cy={c()}
                  r={r()}
                  pathLength="100"
                  stroke-dasharray={`${Math.min(100, value)} 100`}
                />
              </Show>
            </g>
          );
        }}
      </For>
    </svg>
  );
}

/** A line filled as far as the share used. */
function Bar(props: { label: string; value?: number; note: string }) {
  const value = () => props.value ?? 0;
  return (
    <div class="usage-bar" data-tight={value() >= LOW ? "" : undefined}>
      <span>{props.label}</span>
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
      <Show when={props.note}>
        <small>{props.note}</small>
      </Show>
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
  const shares = (limits?: Limits) =>
    (limits?.windows ?? []).map((window) =>
      again(window) ? 0 : window.usedPercent,
    );
  const tight = () => {
    const window = first();
    return !!window && !again(window) && window.usedPercent >= LOW;
  };
  const refresh = () => {
    if (wanted(props.agent)) void askUsage(props.agent);
    for (const agent of others()) if (of(agent).length) void askUsage(agent);
  };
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
          <Show when={mine()[0]}>
            {(limits) => (
              <span class="usage-part" data-tight={tight() ? "" : undefined}>
                <Rings agent={props.agent} values={shares(limits())} size="s" />
              </span>
            )}
          </Show>
          <For each={others().filter((agent) => of(agent).length)}>
            {(agent) => (
              <span class="usage-part" data-more="">
                <Rings agent={agent} values={shares(of(agent)[0])} size="s" />
              </span>
            )}
          </For>
          <Show when={!context() && !mine()[0]}>
            <span class="usage-part">
              <Mark agent={props.agent} />
            </span>
          </Show>
        </button>
      )}
    >
      {(close) => (
        <>
          <header class="usage-head">
            <h2>Agent usage</h2>
            <Show when={wanted(props.agent)}>
              <Button
                type="button"
                size="icon-xs"
                variant="ghost"
                aria-label={`Refresh ${shortAgent(props.agent)} limits`}
                title="Refresh"
                aria-disabled={
                  askedUsage(props.agent).asking ? "true" : undefined
                }
                onClick={refresh}
              >
                <Icon
                  icon={Refresh01Icon}
                  strokeWidth={1.75}
                  class={
                    askedUsage(props.agent).asking ? "animate-spin" : undefined
                  }
                />
              </Button>
            </Show>
          </header>
          <Show when={wanted(props.agent)}>
            <LimitsOf
              agent={props.agent}
              limits={mine()}
              now={now()}
              close={close}
              detail={[model(), effort()].filter(Boolean).join(" ")}
            >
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
            </LimitsOf>
          </Show>
          <Show when={!wanted(props.agent) && (model() || context())}>
            <section class="usage-account">
              <div class="usage-who">
                <Mark agent={props.agent} />
                <div>
                  <h3>{shortAgent(props.agent)}</h3>
                  <Show when={model()}>
                    <span>{[model(), effort()].filter(Boolean).join(" ")}</span>
                  </Show>
                </div>
              </div>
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
          <For each={others().filter((agent) => of(agent).length)}>
            {(agent) => (
              <LimitsOf agent={agent} limits={of(agent)} now={now()} />
            )}
          </For>
          <footer class="usage-foot">
            <button
              type="button"
              onClick={() => {
                close();
                void commands
                  .openSettingsWindow("agents/limits")
                  .catch(() => {});
              }}
            >
              Settings…
            </button>
          </footer>
        </>
      )}
    </Popover>
  );
}

/** The limits of one account: a ring for the glance, a bar per window for the figures. */
function LimitsOf(props: {
  agent: string;
  limits: readonly Limits[];
  now: number;
  close?(): void;
  detail?: string;
  children?: JSX.Element;
}) {
  const asked = () => askedUsage(props.agent);
  const said = (limits?: Limits) => {
    if (asked().failed) return "Not refreshed";
    if (!limits) return "";
    const age = elapsed(limits.at, props.now);
    return age ? `Updated ${age} ago` : "Updated just now";
  };
  const Who = (head: { title: string; limits?: Limits }) => (
    <div class="usage-who">
      <Show
        when={head.limits}
        fallback={<Rings agent={props.agent} values={[0, 0]} size="l" />}
      >
        {(limits) => (
          <Rings
            agent={props.agent}
            values={limits().windows.map((window) =>
              startedAgain(window, props.now) ? 0 : window.usedPercent,
            )}
            size="l"
          />
        )}
      </Show>
      <div>
        <h3>{head.title}</h3>
        <Show when={props.detail}>
          <span>{props.detail}</span>
        </Show>
        <Show
          when={
            !head.limits &&
            asked().failed &&
            props.agent === "claude" &&
            props.close
          }
          fallback={
            <Show when={said(head.limits)}>
              <span role="status">{said(head.limits)}</span>
            </Show>
          }
        >
          {(close) => <LimitsOffer close={close()} />}
        </Show>
      </div>
    </div>
  );
  return (
    <For
      each={props.limits}
      keyed={(limits) => limits.id}
      fallback={
        <Show when={asked().at || props.children}>
          <section class="usage-account">
            <Who title={shortAgent(props.agent)} />
            {props.children}
          </section>
        </Show>
      }
    >
      {(limits, index) => (
        <section class="usage-account">
          <Who title={limitTitle(limits())} limits={limits()} />
          <Show when={index() === 0}>{props.children}</Show>
          <For each={limits().windows} keyed={(limit) => limit.minutes}>
            {(limit) => {
              const again = () => startedAgain(limit(), props.now);
              const resets = () => {
                const at = limit().resetsAt;
                if (at == null) return "";
                return again()
                  ? `Reset ${resetText(at, props.now)}`
                  : `Resets ${resetIn(at, props.now)}`;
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
