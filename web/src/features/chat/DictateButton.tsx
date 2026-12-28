import {
  dictation,
  fieldTarget,
  hasMicrophone,
  speaking,
} from "@/features/dictation";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Mic01Icon } from "@hugeicons/core-free-icons";

/** Speak into the message. The status bar shows the recording. */
export default function DictateButton(props: {
  field: () => HTMLTextAreaElement;
}) {
  if (!hasMicrophone()) return null;
  const title = () => (speaking() ? "Stop and write" : "Dictate");
  return (
    <Button
      type="button"
      size="icon-xs"
      variant="ghost"
      title={title()}
      aria-label={title()}
      aria-pressed={speaking() ? "true" : "false"}
      class={speaking() ? "text-rose-500" : undefined}
      onClick={() =>
        dictation.toggle(() => ({ write: fieldTarget(props.field()) }))
      }
    >
      <Icon icon={Mic01Icon} size={13} strokeWidth={1.75} />
    </Button>
  );
}
