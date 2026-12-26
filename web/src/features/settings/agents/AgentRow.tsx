import { commands as app } from "@/core/commands";
import {
  commands as engine,
  type StatusLineState,
} from "@/core/settingsBindings";
import {
  type AgentLauncherId,
  DEFAULT_AGENT_LAUNCH_COMMANDS,
  displayAgent,
  findAgentLauncher,
  validateAgentLaunchCommand,
} from "@/features/agents";
import "@/features/agents/mark.css";
import { AgentMark } from "@/features/header/AgentMark";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Spinner } from "@/ui/spinner";
import { Switch } from "@/ui/switch";
import { ChevronDown } from "@hugeicons/core-free-icons";
import { createSignal, type Element, onSettled, Show, untrack } from "solid-js";
import type { SettingId } from "../catalog";
import { describeError, SettingsError, useSettings } from "../form";
import { PreferenceInput } from "../preferences/controls";

/** One agent: mark, version, state in words, one action, details in place. */
export function AgentRow(props: {
  agent: AgentLauncherId;
  setting?: SettingId;
  version?: string | null;
  path?: string;
  state: string;
  problem?: string;
  tone?: "good" | "attention";
  busy?: boolean;
  open: boolean;
  onOpen: (open: boolean) => void;
  action?: Element;
  children: Element;
}) {
  const id = untrack(() => `agent-${props.agent}`);
  const name = () => displayAgent(props.agent);
  return (
    <div data-setting={props.setting} class="transition-colors">
      <div class="flex min-h-14 items-center gap-3 py-2.5 pr-2 pl-3.5 max-sm:gap-1.5">
        <span
          class="agent-mark grid size-8 shrink-0 place-items-center rounded-lg bg-muted/60"
          data-agent={props.agent}
        >
          <AgentMark agent={props.agent} size={16} />
        </span>
        <div class="min-w-0 flex-1">
          <div class="flex flex-wrap items-baseline gap-x-2">
            <h3 class="truncate text-[13px] font-medium">{name()}</h3>
            <Show when={props.version}>
              <span class="truncate text-[11.5px] text-muted-foreground tabular-nums">
                {props.version}
              </span>
            </Show>
          </div>
          <p
            role="status"
            class="flex items-center gap-1.5 text-[12px] text-muted-foreground"
          >
            <Show when={props.tone}>
              <span
                aria-hidden="true"
                class={[
                  "size-1.5 shrink-0 rounded-full",
                  props.tone === "good" ? "bg-emerald-500" : "bg-amber-500",
                ]}
              />
            </Show>
            {props.state}
          </p>
        </div>
        <Show when={props.busy}>
          <Spinner class="size-3.5 text-muted-foreground" />
        </Show>
        {props.action}
        <Button
          id={`${id}-toggle`}
          variant="ghost"
          size="icon-sm"
          class="text-muted-foreground"
          aria-label={`${name()} details`}
          aria-expanded={props.open ? "true" : "false"}
          aria-controls={`${id}-details`}
          onClick={() => props.onOpen(!props.open)}
        >
          <Icon
            icon={ChevronDown}
            size={14}
            strokeWidth={1.75}
            class={`transition-transform motion-reduce:transition-none ${props.open ? "rotate-180" : ""}`}
          />
        </Button>
      </div>
      <Show when={props.problem}>
        {(problem) => (
          <div class="px-3.5 pb-3 sm:pl-14.5">
            <SettingsError message={problem()} />
          </div>
        )}
      </Show>
      <Show when={props.open}>
        <div
          id={`${id}-details`}
          class="flex flex-col gap-3.5 border-t border-border/50 p-3.5 sm:pl-14.5"
        >
          {props.children}
        </div>
      </Show>
    </div>
  );
}

export function Line(props: {
  label: string;
  text?: string;
  error?: string;
  children?: Element;
}) {
  return (
    <div class="flex flex-col gap-1.5">
      <div class="flex min-h-7 items-center justify-between gap-5">
        <div class="min-w-0">
          <p class="text-[12.5px]">{props.label}</p>
          <Show when={props.text}>
            <p class="max-w-[50ch] text-[11.5px] leading-relaxed text-muted-foreground">
              {props.text}
            </p>
          </Show>
        </div>
        <div class="flex min-w-0 shrink items-center gap-2">
          {props.children}
        </div>
      </div>
      <SettingsError message={props.error ?? ""} />
    </div>
  );
}

export function AlertsLine(props: {
  agent: AgentLauncherId;
  on: boolean | undefined;
  changed: (on: boolean) => void;
}) {
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const change = async (on: boolean) => {
    setBusy(true);
    setError("");
    try {
      await (on
        ? app.agentEnableHooks(props.agent)
        : app.agentDisableHooks(props.agent));
      props.changed(on);
    } catch (cause) {
      setError(describeError(cause));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Line
      label="Alerts"
      text="Tells Terax when it needs you or is done. New sessions only."
      error={error()}
    >
      <Switch
        aria-label={`${displayAgent(props.agent)} alerts`}
        checked={props.on ?? false}
        disabled={props.on === undefined || busy()}
        onCheckedChange={(on) => void change(on)}
      />
    </Line>
  );
}

export function StartCommandLine(props: { agent: AgentLauncherId }) {
  const settings = useSettings();
  const [error, setError] = createSignal("");
  const value = () =>
    settings.prefs.agentLaunchCommands[props.agent] ??
    findAgentLauncher(props.agent).defaultCommand;
  return (
    <Line
      label="Start command"
      text="For the new tab menu. Options like --model work."
      error={error()}
    >
      <PreferenceInput
        label={`${displayAgent(props.agent)} start command`}
        class="w-56 min-w-0 font-mono"
        value={value()}
        normalize={(text) => text.trim()}
        onCommit={async (text) => {
          const checked = validateAgentLaunchCommand(text);
          setError(checked.ok ? "" : checked.error);
          if (!checked.ok) throw new Error(checked.error);
          await settings.update(
            {
              agentLaunchCommands: {
                ...DEFAULT_AGENT_LAUNCH_COMMANDS,
                ...settings.prefs.agentLaunchCommands,
                [props.agent]: checked.command,
              },
            },
            undefined,
            setError,
          );
        }}
      />
    </Line>
  );
}

export function ProgramLine(props: { path: string }) {
  return (
    <Line label="Program">
      <span class="text-right text-[11.5px] break-all text-muted-foreground select-text">
        {props.path}
      </span>
    </Line>
  );
}

/** Claude's status line entry, the only way to learn the account's limits. */
export function UsageLimitsLine(props: { review(): Promise<unknown> }) {
  const [state, setState] = createSignal<StatusLineState>();
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const ask = async (enabled: boolean | null) => {
    setBusy(true);
    setError("");
    try {
      setState(await engine.settingsClaudeStatusLine(enabled));
    } catch (cause) {
      setError(describeError(cause));
    } finally {
      setBusy(false);
    }
  };
  onSettled(() => {
    // The entry can be changed in an editor while this is open.
    const look = () => void ask(null);
    look();
    window.addEventListener("focus", look);
    return () => window.removeEventListener("focus", look);
  });
  return (
    <Show when={state() !== "unavailable" && (state() || error())}>
      <Line
        label="Usage limits"
        text={
          state() === "theirs"
            ? "You already use a status line in Claude, so Terax leaves it alone."
            : undefined
        }
        error={error()}
      >
        <Switch
          aria-label="Claude usage limits"
          checked={state() === "on"}
          disabled={!state() || state() === "theirs" || busy()}
          onCheckedChange={(on) =>
            // Turning it on changes Claude's settings, so that is reviewed first.
            void ask(on).then(() => (on && !error() ? props.review() : null))
          }
        />
      </Line>
    </Show>
  );
}
