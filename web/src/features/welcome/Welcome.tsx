import { reportError } from "@/app/close";
import { commands, type Welcome as Kind } from "@/core/commands";
import { Button } from "@/ui/button";
import { Dialog } from "@/ui/dialog";
import {
  createEffect,
  createSignal,
  For,
  Match,
  Show,
  Switch,
  untrack,
} from "solid-js";
import { AgentButtons, AgentList, createAgents } from "./AgentSetup";
import { Hello, Moved, Ready } from "./Intro";
import { TOUR, Tour } from "./Tour";
import "./welcome.css";

const STEPS = ["Start", "Features", "Agents", "Ready"] as const;

/**
 * The first start, the first start after an update, or only the agents again.
 * Any answer, also going on with something else, puts it away for good. The
 * palette and Settings bring it back.
 */
export default function Welcome(props: {
  kind: Exclude<Kind, "seen">;
  /** `null` when no tab is open, nothing while tabs are still restored. */
  activeTabId?: number | null;
  palette: boolean;
  onClosed(): void;
}) {
  // Answering changes the setting, and the screen is still leaving then.
  const kind = untrack(() => props.kind);
  const whole = kind !== "agents";
  const [step, setStep] = createSignal(whole ? 0 : 2);
  const [part, setPart] = createSignal(0);
  const [closed, setClosed] = createSignal(false);
  let main!: HTMLDivElement;
  const agents = createAgents(() => main.focus());

  const goOn = () => {
    setClosed(true);
    commands.settingsUpdate({ welcome: "seen" }, true).catch(reportError);
  };
  const answer = () => {
    goOn();
    props.onClosed();
  };
  createEffect(
    () => [props.activeTabId, props.palette] as const,
    ([tab, palette], before) => {
      if (!before || closed()) return;
      const [tabBefore, paletteBefore] = before;
      if (
        (palette && !paletteBefore) ||
        (tabBefore !== undefined && tab !== tabBefore)
      )
        goOn();
    },
  );
  const go = (to: number) => {
    if (!whole || to < 0 || to >= STEPS.length) return;
    setStep(to);
    main.focus();
  };
  /** One page on, and in the tour one feature on. */
  const move = (by: 1 | -1) => {
    const next = part() + by;
    if (step() !== 1 || next < 0 || next >= TOUR.length) return go(step() + by);
    setPart(next);
    main.focus();
  };
  const title = () =>
    step() === 3
      ? "You are all set"
      : step() === 2
        ? agents.title()
        : step() === 1
          ? kind === "new"
            ? "What you can do"
            : "What's new"
          : kind === "new"
            ? "Welcome to Terax"
            : "Terax 1.0";
  return (
    <Show when={!closed()}>
      <Dialog
        title={title()}
        hideHeader={whole && step() !== 1}
        onDismiss={answer}
        keepOpenOutside={whole}
        showCloseButton={false}
        // Not a button: a key meant for the terminal must not press it.
        initialFocus={() => main}
        class={
          whole
            ? "wl wl-whole sm:max-w-[900px]"
            : "wl top-[max(1rem,18vh)] max-h-[calc(82vh-1rem)] translate-y-0 sm:max-w-[460px]"
        }
        onKeyDown={(event) => {
          if (event.target !== main) return;
          if (event.key === "ArrowRight") move(1);
          if (event.key === "ArrowLeft") move(-1);
        }}
      >
        <div ref={main} tabindex={-1} class="wl-main" data-step={step()}>
          <Switch>
            <Match when={step() === 0}>
              {kind === "new" ? <Hello /> : <Moved />}
            </Match>
            <Match when={step() === 1}>
              <Tour at={part()} onPick={setPart} />
            </Match>
            <Match when={step() === 2}>
              <div class={whole ? "wl-intro" : undefined}>
                <Show when={whole}>
                  <h2>{agents.title()}</h2>
                </Show>
                <AgentList of={agents} />
              </div>
            </Match>
            <Match when={step() === 3}>
              <Ready />
            </Match>
          </Switch>
        </div>
        <div class="wl-foot">
          <Show when={whole}>
            <nav class="wl-steps" aria-label="Steps">
              <For each={STEPS}>
                {(name, index) => (
                  <button
                    type="button"
                    aria-label={name}
                    aria-current={step() === index() ? "step" : undefined}
                    onClick={() => go(index())}
                  />
                )}
              </For>
            </nav>
          </Show>
          <Switch>
            <Match when={step() < 2}>
              <Button variant="ghost" onClick={answer}>
                Skip
              </Button>
              <Button onClick={() => move(1)}>Continue</Button>
            </Match>
            <Match when={step() === 2}>
              <AgentButtons
                of={agents}
                more={whole}
                onDone={whole ? () => go(3) : answer}
              />
            </Match>
            <Match when={step() === 3}>
              <Button onClick={answer}>Open Terax</Button>
            </Match>
          </Switch>
        </div>
      </Dialog>
    </Show>
  );
}
