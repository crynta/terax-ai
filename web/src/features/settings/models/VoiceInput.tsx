import { menuRow } from "@/ui/menuStyles";
import { cn } from "@/core/utils";
import { DropdownItem } from "@/ui/Dropdown";
import type { SttProvider } from "@/core/commands";
import { Icon } from "@/ui/Icon";
import { Mic01Icon } from "@hugeicons/core-free-icons";
import {
  STT_PROVIDER_LABELS,
  WHISPERCPP_DEFAULT_BASE_URL,
} from "@/features/chat";
import { For, Show } from "solid-js";
import { useSettings } from "../form";
import { cardClass, FieldRow, ModelInput, ModelMenu } from "./controls";

const STT_DESCRIPTION: Record<SttProvider, string> = {
  openai:
    "Uses your official OpenAI API key and the Whisper model for transcription.",
  groq: "Uses your official Groq API key and Groq's Whisper endpoint for transcription.",
  whispercpp:
    "Connects to a local Whisper.cpp server for fully offline transcription.",
};

export function VoiceInput() {
  const settings = useSettings();
  return (
    <div class={`${cardClass} gap-3`}>
      <div class="flex items-center gap-2">
        <Icon icon={Mic01Icon} size={15} strokeWidth={1.5} />
        <span class="text-[12.5px] font-medium">Voice input</span>
      </div>
      <FieldRow label="Provider">
        <ModelMenu
          label="Voice provider"
          summary={
            <span>{STT_PROVIDER_LABELS[settings.prefs.sttProvider]}</span>
          }
          class="min-w-44 p-1"
        >
          {(close) => (
            <For each={Object.keys(STT_PROVIDER_LABELS) as SttProvider[]}>
              {(sttProvider) => (
                <DropdownItem
                  as="button"
                  type="button"
                  class={cn(
                    menuRow,
                    "gap-2 text-[12px]",
                    sttProvider === settings.prefs.sttProvider &&
                      "bg-accent/50",
                  )}
                  onSelect={() => {
                    void settings.update({ sttProvider }).catch(() => {});
                    close();
                  }}
                >
                  {STT_PROVIDER_LABELS[sttProvider]}
                </DropdownItem>
              )}
            </For>
          )}
        </ModelMenu>
      </FieldRow>
      <p class="text-[10.5px] leading-relaxed text-muted-foreground">
        {STT_DESCRIPTION[settings.prefs.sttProvider]}
      </p>
      <Show when={settings.prefs.sttProvider === "groq"}>
        <FieldRow label="Model">
          <ModelInput
            label="Speech model"
            value={settings.prefs.groqSttModel}
            placeholder="whisper-large-v3-turbo"
            save={(groqSttModel) => settings.update({ groqSttModel })}
          />
        </FieldRow>
      </Show>
      <Show when={settings.prefs.sttProvider === "whispercpp"}>
        <FieldRow label="Base URL">
          <ModelInput
            label="Whisper.cpp Base URL"
            value={settings.prefs.whispercppBaseURL}
            placeholder={WHISPERCPP_DEFAULT_BASE_URL}
            save={(whispercppBaseURL) => settings.update({ whispercppBaseURL })}
          />
        </FieldRow>
      </Show>
    </div>
  );
}
