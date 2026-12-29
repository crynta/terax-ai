import type { SttProvider } from "@/core/commands";
import { IS_MAC } from "@/core/platform";
import {
  STT_PROVIDER_LABELS,
  WHISPERCPP_DEFAULT_BASE_URL,
} from "@/features/chat";
import { Show } from "solid-js";
import { SettingGroup, SettingRow, useSettings } from "../form";
import { SelectRow } from "../preferences/controls";
import { ModelInput } from "./controls";

const STT_DESCRIPTION: Record<SttProvider, string> = {
  openai: "Goes to OpenAI, with your key.",
  groq: "Goes to Groq, with your key.",
  whispercpp: "Stays on this computer. Needs a running Whisper.cpp server.",
  apple: "Stays on this Mac.",
};

export function VoiceInput(props: { configured: ReadonlySet<string> }) {
  const settings = useSettings();
  const provider = () => settings.prefs.sttProvider;
  const description = () =>
    (provider() === "openai" || provider() === "groq") &&
    !props.configured.has(provider())
      ? `No ${provider() === "groq" ? "Groq" : "OpenAI"} key yet.${IS_MAC ? " Until then this Mac listens." : ""}`
      : STT_DESCRIPTION[provider()];
  return (
    <SettingGroup title="Voice">
      <SelectRow
        field="sttProvider"
        class="w-56"
        description={description()}
        choices={(Object.keys(STT_PROVIDER_LABELS) as SttProvider[])
          .filter((id) => id !== "apple" || IS_MAC || id === provider())
          .map((id) => [id, STT_PROVIDER_LABELS[id]] as const)}
      />
      <Show when={settings.prefs.sttProvider === "groq"}>
        <SettingRow setting="groqSttModel">
          <ModelInput
            label="Speech model"
            value={settings.prefs.groqSttModel}
            placeholder="whisper-large-v3-turbo"
            save={(groqSttModel) => settings.update({ groqSttModel })}
            class="h-8 w-56 font-mono text-[12px] md:text-[12px]"
          />
        </SettingRow>
      </Show>
      <Show when={settings.prefs.sttProvider === "whispercpp"}>
        <SettingRow setting="whispercppBaseURL">
          <ModelInput
            label="Whisper.cpp address"
            value={settings.prefs.whispercppBaseURL}
            placeholder={WHISPERCPP_DEFAULT_BASE_URL}
            save={(whispercppBaseURL) => settings.update({ whispercppBaseURL })}
            class="h-8 w-56 font-mono text-[12px] md:text-[12px]"
          />
        </SettingRow>
      </Show>
    </SettingGroup>
  );
}
