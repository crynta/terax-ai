import { Button } from "@/ui/button";
import { createSignal } from "solid-js";
import { describeError, SettingsError } from "../form";

export function CopyCommand(props: { command: string }) {
  const [copied, setCopied] = createSignal(false);
  const [error, setError] = createSignal("");
  return (
    <>
      <div class="flex items-center gap-2 rounded-lg bg-foreground/[0.05] py-1.5 pr-1.5 pl-3">
        <code class="min-w-0 flex-1 font-mono text-[12px] break-all select-text">
          {props.command}
        </code>
        <Button
          variant="outline"
          size="xs"
          onClick={() =>
            void navigator.clipboard
              .writeText(props.command)
              .then(() => setCopied(true))
              .catch((cause) => setError(describeError(cause)))
          }
        >
          {copied() ? "Copied" : "Copy"}
        </Button>
      </div>
      <SettingsError message={error()} />
    </>
  );
}
