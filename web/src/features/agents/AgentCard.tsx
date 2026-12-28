import {
  commands,
  type HookDecision_Deserialize,
  type PromptAnswer_Deserialize,
  type PromptChoice,
} from "@/core/commands";
import { type AgentAnswer, AgentRequest } from "@/features/agents";
import type { AgentAsk } from "@/features/agents/lib/agentList";
import { isCut } from "@/features/agents/lib/format";
import { Button } from "@/ui/button";
import { createSignal, type Element, Show, untrack } from "solid-js";
import { AgentMessage, reason } from "./AgentMessage";

export const GUARD_MS = 400;

// In the order they are shown. The two short ones always share the first line.
const choices: Record<string, string> = {
  allow: "Allow once",
  deny: "Deny",
  allowForSession: "Allow for this session",
  openTerminal: "Open terminal",
};
const wants: Record<string, string> = {
  command: "Wants to run a command",
  fileChange: "Wants to change files",
  permissions: "Wants more access",
  trust: "Wants to trust this folder",
};

const bodyOf = (ask: AgentAsk) =>
  (ask.prompt?.prompt ?? ask.permission ?? {}) as Partial<
    Record<string, string | null>
  > & { paths?: string[]; options?: string[] };

/** What it waits for, in one line. */
export function want(ask: AgentAsk, place?: string) {
  const body = bodyOf(ask);
  return (
    body.text ??
    (body.tool
      ? `Wants to use ${body.tool}`
      : (wants[body.kind ?? ""] ??
        `Waits for you in ${
          /app$/.test(place ?? "")
            ? `the ${place}`
            : place === "Terminal"
              ? "another terminal"
              : place
                ? "the background"
                : "its terminal"
        }`))
  );
}

/** One request, with its whole text and only the answers it allows. */
export function AgentCard(props: {
  ask: AgentAsk;
  name: string;
  lead?: string;
  project?: string;
  /** How long it waits. */
  time?: string;
  /** The app it runs in, when that is not Terax. */
  place?: string;
  agent: string;
  icon: Element;
  movedAt: number;
  openTerminal(): Promise<unknown>;
}) {
  const [writing, setWriting] = createSignal(false);
  const { id, permission: asked } = untrack(() => props.ask);
  const prompt = () => props.ask.prompt;
  const permission = () => props.ask.permission;
  const body = () => bodyOf(props.ask);
  const preview = () =>
    body().command ??
    body().paths?.join("\n") ??
    body().summary ??
    body().inputPreview ??
    body().path ??
    "";
  const cut = () =>
    !body().text && !!(prompt() || permission()) && isCut(preview());
  const open: AgentAnswer = {
    label: /app$/.test(props.place ?? "")
      ? `Open ${props.place}`
      : "Open terminal",
    variant: "secondary",
    run: () => props.openTerminal(),
  };
  const reply = (answer: PromptAnswer_Deserialize) =>
    commands.orchAnswerPrompt(id, answer);
  const decide = (
    label: string,
    decision: HookDecision_Deserialize,
    variant?: AgentAnswer["variant"],
  ): AgentAnswer => ({
    label,
    variant,
    run: () => commands.agentDecisionRespond(asked?.requestId ?? "", decision),
  });
  const can = (choice: PromptChoice) => prompt()?.choices.includes(choice);

  const answers = (): AgentAnswer[] => {
    const request = permission();
    if (request?.requestId)
      return [
        ...(cut() ? [] : [decide("Allow once", { behavior: "allow" })]),
        decide("Deny", { behavior: "deny" }, "destructive"),
        decide("Ask in terminal", { behavior: "ask" }, "ghost"),
        ...(cut()
          ? []
          : request.suggestions.map(({ label }, remember) =>
              decide(label, { behavior: "allow", remember }, "ghost"),
            )),
      ];
    if (!prompt()) return [open];
    return [
      ...Object.keys(choices)
        .filter(
          (choice) =>
            can(choice as PromptChoice) &&
            !(cut() && choice.startsWith("allow")),
        )
        .map(
          (kind): AgentAnswer => ({
            label: choices[kind],
            variant:
              kind === "allow"
                ? undefined
                : kind === "deny"
                  ? "destructive"
                  : "ghost",
            run: () =>
              kind === "openTerminal"
                ? props.openTerminal()
                : reply({ kind } as PromptAnswer_Deserialize),
          }),
        ),
      ...((can("answer") && body().options) || []).map(
        (text): AgentAnswer => ({
          label: text,
          variant: "secondary",
          run: () => reply({ kind: "answer", text }),
        }),
      ),
    ];
  };

  return (
    <>
      <AgentRequest
        title={
          <>
            <span class="agent-line">
              <span class="agent-mark" data-agent={props.agent}>
                {props.icon}
              </span>
              <span class="for-who">
                <span class="agent-name">{props.name}</span>
                <span class="for-in">{props.project}</span>
              </span>
              <Show when={props.time}>
                <span class="agent-end">{props.time}</span>
              </Show>
            </span>
            <Show when={props.lead}>
              <span class="agent-for">for {props.lead}</span>
            </Show>
            <span class={body().text ? "agent-question" : "agent-want"}>
              {want(props.ask, props.place)}
            </span>
          </>
        }
        preview={preview()}
        note={
          cut()
            ? permission()
              ? "Shortened. Ask in terminal to see it all."
              : "Not shown in full, so not allowed here."
            : ""
        }
        guardMs={GUARD_MS}
        movedAt={props.movedAt}
        failure={reason}
        answers={answers()}
      />
      <Show when={can("answer")}>
        <Show
          when={writing() || !body().options?.length}
          fallback={
            <Button
              type="button"
              size="xs"
              variant="ghost"
              class="agent-other"
              onClick={() => setWriting(true)}
            >
              Write an answer
            </Button>
          }
        >
          <AgentMessage
            id={id}
            label="Answer"
            focus={writing()}
            send={(text) => reply({ kind: "answer", text })}
          />
        </Show>
      </Show>
    </>
  );
}
