import type {
  OrchError_Serialize,
  OrchErrorCode,
  OrchSent,
} from "@/core/commands";
import { Button } from "@/ui/button";
import { Textarea } from "@/ui/textarea";
import { createSignal, onCleanup, onSettled, untrack } from "solid-js";

// Kept outside the view: switching to Files must not lose a half-written message.
const drafts = new Map<string, string>();

const reasons: Partial<Record<OrchErrorCode | "noTerminal", string>> = {
  not_found: "This has already ended.",
  already_ended: "This has already ended.",
  cap_reached: "Too many messages are waiting for it.",
  connector_down: "Terax lost contact with this agent.",
  access_exceeds_lead: "Terax could not verify worker permissions.",
  agent_unavailable: "It is not available right now.",
  noTerminal: "Its terminal cannot be opened here yet.",
};
export const reason = (error: unknown) =>
  reasons[(error as OrchError_Serialize).code] ??
  "That did not work. Try again.";

export function AgentMessage(props: {
  id: string;
  label: string;
  send(text: string): Promise<OrchSent | null>;
  onSent?(status: string): void;
  onClose?(): void;
  focus?: boolean;
}) {
  const id = untrack(() => props.id);
  const [text, setText] = createSignal(drafts.get(id) ?? "");
  const [failure, setFailure] = createSignal("");
  let form!: HTMLFormElement;
  onSettled(() => {
    if (props.focus) form.querySelector("textarea")?.focus();
  });
  onCleanup(() => {
    if (form.contains(document.activeElement))
      form.closest<HTMLElement>("[data-agent]")?.focus({ preventScroll: true });
  });
  const edit = (value: string) => {
    drafts.set(id, value);
    setText(value);
  };
  const send = async () => {
    const value = text().trim();
    if (!value) return;
    edit("");
    setFailure("");
    try {
      const sent = await props.send(value);
      if (sent?.delivery === "failed") throw sent;
      props.onSent?.(
        sent?.delivery === "queued"
          ? "Queued. It will read this when it can."
          : "Sent",
      );
    } catch (error) {
      edit(value + text());
      setFailure(reason(error));
    }
  };
  return (
    <form
      ref={form}
      class="agent-send"
      onSubmit={(event) => {
        event.preventDefault();
        void send();
      }}
    >
      <Textarea
        rows={1}
        aria-label={props.label}
        placeholder={props.label}
        value={text()}
        onInput={(event) => edit(event.currentTarget.value)}
        onKeyDown={(event) => {
          if (event.key === "Escape") props.onClose?.();
          // WebKit reports the Enter that ends a composition as key code 229.
          if (event.key !== "Enter" || event.shiftKey || event.keyCode === 229)
            return;
          event.preventDefault();
          void send();
        }}
      />
      <Button
        type="submit"
        size="xs"
        variant="secondary"
        disabled={!text().trim()}
      >
        Send
      </Button>
      <p role="alert" class="agent-note">
        {failure()}
      </p>
    </form>
  );
}
