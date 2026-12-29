import "@/features/agents/mark.css";
import { AgentMark } from "@/features/header/AgentMark";
import { Button } from "@/ui/button";
import { Spinner } from "@/ui/spinner";
import { createSignal, type Element, Match, Show, Switch } from "solid-js";
import { createTimers } from "./play";

type State = "working" | "waiting" | "done";

function Session(props: {
  agent: string;
  name: string;
  text: string;
  state: State;
  child?: boolean;
  children?: Element;
}) {
  return (
    <div class="wl-session" data-child={props.child ? "" : undefined}>
      <span class="agent-mark" data-agent={props.agent}>
        <AgentMark agent={props.agent} size={16} />
      </span>
      <span class="wl-session-text">
        <b>{props.name}</b>
        <small>{props.text}</small>
      </span>
      <Switch>
        <Match when={props.state === "working"}>
          <Spinner class="size-3.5 text-muted-foreground" />
        </Match>
        <Match when={props.state === "waiting"}>
          <span class="wl-waiting">Waiting</span>
        </Match>
        <Match when={props.state === "done"}>
          <span class="wl-done">Done</span>
        </Match>
      </Switch>
      {props.children}
    </div>
  );
}

/** A lead, its two workers, and one question between them. */
export function AgentsScene() {
  const [at, setAt] = createSignal<"asks" | "runs" | "reports" | "done">(
    "asks",
  );
  const { after } = createTimers();
  const allow = () => {
    setAt("runs");
    after(1500, () => setAt("reports"));
    after(3100, () => setAt("done"));
  };
  const over = () => at() === "reports" || at() === "done";
  return (
    <div class="wl-agents-scene">
      <p class="wl-said">
        Ship the coupon rules. Let Codex check them and Claude write the docs.
      </p>
      <Session
        agent="claude"
        name="Ship the coupon rules"
        text={
          at() === "done"
            ? "Coupons work, the docs are written"
            : at() === "reports"
              ? "Reading what Codex found"
              : "Handed out two tasks"
        }
        state={at() === "done" ? "done" : "working"}
      />
      <Session
        child
        agent="codex"
        name="Check the coupon tests"
        text={
          at() === "asks"
            ? "Wants to run a command"
            : at() === "runs"
              ? "pnpm test checkout"
              : "42 tests pass"
        }
        state={at() === "asks" ? "waiting" : over() ? "done" : "working"}
      >
        <Show when={at() === "asks"}>
          <div class="wl-ask">
            <code>pnpm test checkout</code>
            <Button size="sm" onClick={allow}>
              Allow
            </Button>
          </div>
        </Show>
      </Session>
      <Session
        child
        agent="claude"
        name="Write the coupon docs"
        text={at() === "asks" ? "Edited coupons.md" : "One page, two examples"}
        state={at() === "asks" ? "working" : "done"}
      />
      <Button
        variant="ghost"
        size="sm"
        class="wl-again"
        disabled={at() !== "done"}
        onClick={() => setAt("asks")}
      >
        Again
      </Button>
    </div>
  );
}
