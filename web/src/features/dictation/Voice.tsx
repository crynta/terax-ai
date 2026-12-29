import { Cancel01Icon, Mic01Icon, StopIcon } from "@hugeicons/core-free-icons";
import {
  createEffect,
  createSignal,
  For,
  Match,
  onCleanup,
  Show,
  Switch,
} from "solid-js";
import { commands } from "@/core/commands";
import { useTerminalAgents } from "@/features/terminal/terminalAgents";
import { Icon } from "@/ui/Icon";
import { Spinner } from "@/ui/spinner";
import "./dictation.css";
import { placeOf } from "./lib/target";
import { dictation, onLevel, speaking, view } from "./recorder";

const BARS = [0.5, 0.85, 1, 0.7, 0.4];

const clock = (since: number, now: number) => {
  const seconds = Math.max(0, Math.floor((now - since) / 1000));
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
};

function Close(props: { label: string; run: () => void }) {
  return (
    <button
      type="button"
      aria-label={props.label}
      title={props.label}
      onClick={() => props.run()}
    >
      <Icon icon={Cancel01Icon} size={11} strokeWidth={2} />
    </button>
  );
}

function Time(props: { since: number }) {
  const [now, setNow] = createSignal(Date.now());
  const timer = setInterval(() => setNow(Date.now()), 500);
  onCleanup(() => clearInterval(timer));
  return <span class="voice-time">{clock(props.since, now())}</span>;
}

function Stop(props: { label: string; shortcut: string }) {
  const title = () => `${props.label} (${props.shortcut})`;
  return (
    <button
      type="button"
      class="voice-stop"
      aria-label={props.label}
      title={title()}
      onClick={() => dictation.toggle(() => ({ write: () => false }))}
    >
      <Icon icon={StopIcon} size={11} strokeWidth={2} />
    </button>
  );
}

function Bars() {
  let bars!: HTMLSpanElement;
  onCleanup(
    onLevel((level) => bars?.style.setProperty("--level", level.toFixed(2))),
  );
  return (
    <span ref={bars} class="voice-bars" aria-hidden="true">
      <For each={BARS}>{(share) => <i style={`--share:${share}`} />}</For>
    </span>
  );
}

/** Speak, and the words arrive where the keyboard was. */
export default function Voice(props: {
  shortcut: string;
  /** The terminal in front. */
  terminal: () => Parameters<typeof placeOf>[1];
  /** Hands over what the shortcut calls. */
  ref: (toggle: () => void) => void;
}) {
  const toggle = () =>
    dictation.toggle(() => placeOf(document.activeElement, props.terminal()));
  props.ref(toggle);
  const agents = useTerminalAgents();
  // Elsewhere the shortcut alone starts it, and then the sign appears.
  const offered = () => {
    const pty = props.terminal()?.ptyId;
    const agent = pty === undefined ? undefined : agents()?.[pty]?.session;
    return (
      !!agent &&
      agent.state !== "exited" &&
      agent.agent.toLowerCase() === "claude"
    );
  };
  createEffect(speaking, (on) => {
    if (!on) return;
    const cancel = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.isComposing) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      dictation.cancel();
    };
    window.addEventListener("keydown", cancel, true);
    return () => window.removeEventListener("keydown", cancel, true);
  });
  const as = <K extends ReturnType<typeof view>["is"]>(is: K) => {
    const now = view();
    return now.is === is
      ? (now as Extract<ReturnType<typeof view>, { is: K }>)
      : undefined;
  };
  // The keyboard stays where the words will go.
  return (
    <div
      class={["voice", { "voice-idle": view().is === "idle" }]}
      hidden={view().is === "idle" && !offered()}
      role="group"
      aria-label="Voice"
      aria-live="polite"
      onMouseDown={(event) => event.preventDefault()}
    >
      <Switch>
        <Match when={as("idle")}>
          <button
            type="button"
            aria-label="Dictate"
            title={`Dictate (${props.shortcut})`}
            onClick={toggle}
          >
            <Icon icon={Mic01Icon} size={14} strokeWidth={1.75} />
          </button>
        </Match>
        <Match when={as("recording")}>
          {(now) => (
            <>
              <Bars />
              <Time since={now().since} />
              <Close label="Cancel (Esc)" run={() => dictation.cancel()} />
              {/* Last, because a second click where it began must not cancel. */}
              <Stop label="Stop and write" shortcut={props.shortcut} />
            </>
          )}
        </Match>
        <Match when={as("claude")}>
          {(now) => (
            <>
              <span
                class="voice-live terax-blink"
                role="img"
                aria-label="Claude is listening"
                title="Claude is listening"
              />
              <Time since={now().since} />
              <Stop label="Stop" shortcut={props.shortcut} />
            </>
          )}
        </Match>
        <Match when={as("opening") || as("writing")}>
          <Spinner class="size-3" aria-label="Voice" />
          <span>{view().is === "writing" ? "Writing" : "Microphone"}</span>
          <Close label="Cancel" run={dictation.drop} />
        </Match>
        <Match when={as("canceled")}>
          <span>Canceled</span>
          <button
            type="button"
            class="voice-word"
            onClick={() => dictation.again()}
          >
            Write it anyway
          </button>
          <Close label="Throw away" run={dictation.drop} />
        </Match>
        <Match when={as("failed")}>
          {(now) => (
            <>
              <span class="voice-text" title={now().why}>
                {now().why}
              </span>
              <button
                type="button"
                class="voice-word"
                onClick={() => dictation.again()}
              >
                Try again
              </button>
              <Close label="Throw away" run={dictation.drop} />
            </>
          )}
        </Match>
        <Match when={as("note")}>
          {(now) => (
            <>
              <span class="voice-text" title={now().text}>
                {now().text}
              </span>
              <Show when={now().settings}>
                <button
                  type="button"
                  class="voice-word"
                  onClick={() => {
                    dictation.drop();
                    void commands
                      .openSettingsWindow("models")
                      .catch(console.error);
                  }}
                >
                  Settings
                </button>
              </Show>
              <Close label="Close" run={dictation.drop} />
            </>
          )}
        </Match>
      </Switch>
    </div>
  );
}
