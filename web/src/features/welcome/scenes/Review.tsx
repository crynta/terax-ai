import "@/features/agents/mark.css";
import { AgentMark } from "@/features/header/AgentMark";
import { Button } from "@/ui/button";
import { FileIcon } from "@/ui/FileIcon";
import { Icon } from "@/ui/Icon";
import { Spinner } from "@/ui/spinner";
import {
  Comment01Icon,
  RefreshIcon,
  Tick02Icon,
} from "@hugeicons/core-free-icons";
import { createSignal, Show } from "solid-js";
import { Code, piece } from "./Code";
import { createTimers } from "./play";

const lines = (sum: string) =>
  piece(
    " export function total(lines: Line[]) {",
    "   let sum = 0;",
    "   for (const { sku, quantity } of lines) {",
    "-    sum += 10 * quantity;",
    `+    sum += ${sum};`,
    "   }",
    "   return sum;",
    " }",
  );
const BEFORE = lines("rates[sku] * quantity");
const AFTER = lines("(rates[sku] ?? 10) * quantity");
const CHANGED = 4;

/** One comment, from the line to the agent and back. */
export function ReviewScene() {
  const [at, setAt] = createSignal<"look" | "write" | "sent" | "done">("look");
  const [text, setText] = createSignal("");
  const { after } = createTimers();
  const open = () => {
    setText("A new product has no rate yet");
    setAt("write");
  };
  const send = () => {
    if (!text().trim()) return;
    setAt("sent");
    after(1700, () => setAt("done"));
  };
  const sent = () => at() === "sent" || at() === "done";
  return (
    <div class="wl-window">
      <div class="wl-bar">
        <span class="wl-file">
          <FileIcon name="total.ts" />
          total.ts
          <span class="wl-plus">+1</span>
          <span class="wl-minus">−1</span>
        </span>
        <span class="wl-gap" />
        <Show when={at() === "done"}>
          <button
            type="button"
            class="wl-icon"
            aria-label="Play again"
            title="Play again"
            onClick={() => setAt("look")}
          >
            <Icon icon={RefreshIcon} size={14} strokeWidth={1.75} />
          </button>
        </Show>
      </div>
      <Code
        hunk={at() === "done" ? AFTER : BEFORE}
        file="total.ts"
        fresh={at() === "done" ? CHANGED : undefined}
        after={(index) => (
          <Show when={index === CHANGED && at() === "look"}>
            <button type="button" class="wl-comment" onClick={open}>
              <Icon icon={Comment01Icon} size={13} strokeWidth={1.75} />
              Comment
            </button>
          </Show>
        )}
      />
      <Show when={at() === "write"}>
        <form
          class="wl-write"
          onSubmit={(event) => {
            event.preventDefault();
            send();
          }}
        >
          <input
            ref={(input) => queueMicrotask(() => input.focus())}
            aria-label="Comment"
            value={text()}
            onInput={(event) => setText(event.currentTarget.value)}
          />
          <Button size="sm" type="submit" disabled={!text().trim()}>
            Send
          </Button>
        </form>
      </Show>
      <Show when={sent()}>
        <div class="wl-sent" role="status">
          <span class="agent-mark" data-agent="claude">
            <AgentMark agent="claude" size={15} />
          </span>
          <span>{text()}</span>
          <Show
            when={at() === "done"}
            fallback={<Spinner class="size-3.5 text-muted-foreground" />}
          >
            <Icon
              icon={Tick02Icon}
              size={15}
              strokeWidth={2}
              class="wl-plus"
              aria-label="Changed"
            />
          </Show>
        </div>
      </Show>
    </div>
  );
}
