import type { Preview_Serialize as Preview } from "@/core/settingsBindings";
import { displayAgent } from "@/features/agents";
import { For, Show } from "solid-js";
import type { SetupAgent } from "./state";

export function CodexTrust() {
  return (
    <p id="codex-hook-review" class="text-[12.5px] leading-relaxed">
      Codex may ask you to review hooks on restart. Check the four Terax hooks
      in hooks.json. Approve only matching commands you trust.
    </p>
  );
}

const LIMITS =
  "A status line entry tells Terax how much of your Claude limits is used. Claude then hides its “? for shortcuts” hint.";

/** What would be written to the files of one agent, and what it is for. */
export function Changes(props: {
  agent: SetupAgent;
  plan: Preview & { removing?: boolean };
}) {
  const name = () => displayAgent(props.agent);
  const codexSetup = () => props.agent === "codex" && !props.plan.removing;
  const text = () => {
    if (props.plan.removing)
      return `Remove Terax setup from ${name()} and keep your custom entries.`;
    if (props.plan.limits === "only") return LIMITS;
    const tools = props.plan.coordination
      ? "MCP tools let it start and stop workers, send messages and read replies without asking each time."
      : "Agent tools require macOS or Linux.";
    return [
      `Hooks let ${name()} send alerts to Terax.`,
      tools,
      props.plan.limits === "added" && LIMITS,
    ]
      .filter(Boolean)
      .join(" ");
  };
  const replaced = () =>
    props.plan.removing ? 0 : (props.plan.replacements ?? 0);
  return (
    <>
      <p class="text-[12.5px] leading-relaxed">{text()}</p>
      <Show when={codexSetup()}>
        <CodexTrust />
      </Show>
      <Show when={replaced()}>
        <p class="text-[11.5px] text-muted-foreground">
          {replaced() === 1
            ? "Replaces 1 older Terax hook."
            : `Replaces ${replaced()} older Terax hooks.`}
        </p>
      </Show>
      <For
        each={props.plan.files}
        fallback={
          <p class="text-[11.5px] text-muted-foreground">
            No file has to change.
          </p>
        }
      >
        {(file) => (
          <div class="min-w-0 rounded-lg bg-foreground/[0.04] px-3 py-2">
            <p class="mb-1.5 text-[12px] font-medium break-all select-text">
              {file.path}
            </p>
            <pre
              tabindex={0}
              class="max-h-44 overflow-auto rounded-sm font-mono text-[11.5px] leading-relaxed break-all whitespace-pre-wrap text-muted-foreground outline-none select-text focus-visible:ring-2 focus-visible:ring-ring/40"
            >
              {file.edits.join("\n")}
            </pre>
          </div>
        )}
      </For>
    </>
  );
}
