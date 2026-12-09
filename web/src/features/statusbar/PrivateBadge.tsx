import { Tooltip } from "@/ui/Tooltip";
import { Icon } from "@/ui/Icon";
import { IncognitoIcon } from "@hugeicons/core-free-icons";

export default function PrivateBadge() {
  return (
    <Tooltip
      label="AI can't see this terminal's output. Use it for secrets, SSH, or anything you don't want sent to the model."
      side="top"
      class="max-w-64 text-[11px] leading-relaxed"
    >
      {(Trigger) => (
        <Trigger
          as="span"
          tabindex={0}
          class="flex shrink-0 cursor-default items-center gap-1 rounded-full bg-amber-500/15 px-2 py-0.5 text-[10.5px] font-medium text-amber-700 dark:text-amber-400"
        >
          <Icon icon={IncognitoIcon} size={11} strokeWidth={2} />
          <span>Private: hidden from AI</span>
        </Trigger>
      )}
    </Tooltip>
  );
}
