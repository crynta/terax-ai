import type {
  CustomEndpoint,
  SettingsPatch_Deserialize,
} from "@/core/commands";
import type { EndpointEdit } from "@/core/settingsBindings";
import { Icon } from "@/ui/Icon";
import { ArrowUpRight01Icon, ChevronDown } from "@hugeicons/core-free-icons";
import { endpointConfigured, type ProviderInfo } from "@/features/chat";
import { openUrl } from "@tauri-apps/plugin-opener";
import { createSignal, Show, untrack } from "solid-js";
import { useSettings } from "../form";
import {
  Connected,
  cardClass,
  EndpointTestStatus,
  EndpointUrl,
  FieldRow,
  ModelInput,
  RemoveButton,
  useEndpointTest,
} from "./controls";
import { KeyEditor } from "./KeyEditor";
import { ProviderIcon } from "@/features/chat/ProviderIcon";

const LOCAL_META = {
  lmstudio: {
    url: "lmstudioBaseURL",
    model: "lmstudioModelId",
    urlPlaceholder: "http://localhost:1234/v1",
    modelPlaceholder: "qwen2.5-coder-7b-instruct",
    description:
      "Run GGUF models via LM Studio's server. Turn it on in its Developer tab.",
    hint: "The id of the model loaded in LM Studio.",
  },
  mlx: {
    url: "mlxBaseURL",
    model: "mlxModelId",
    urlPlaceholder: "http://127.0.0.1:8080/v1",
    modelPlaceholder: "mlx-community/Qwen2.5-Coder-7B-Instruct-4bit",
    description:
      "Apple-silicon inference via mlx_lm.server (pip install mlx-lm).",
    hint: "The Hugging Face repo path you launched mlx_lm.server with.",
  },
  ollama: {
    url: "ollamaBaseURL",
    model: "ollamaModelId",
    urlPlaceholder: "http://localhost:11434/v1",
    modelPlaceholder: "qwen2.5-coder:7b",
    description: "Local models via Ollama's built-in OpenAI-compatible API.",
    hint: "The model name from `ollama list` / `ollama pull`.",
  },
  openrouter: {
    url: null,
    model: "openrouterModelId",
    urlPlaceholder: "",
    modelPlaceholder: "anthropic/claude-sonnet-5",
    description: "Any model on OpenRouter. Type its full provider/model id.",
    hint: "Browse ids at openrouter.ai/models.",
  },
} as const;

export function localMeta(id: string) {
  return Object.hasOwn(LOCAL_META, id)
    ? LOCAL_META[id as keyof typeof LOCAL_META]
    : undefined;
}

type Credential = {
  masked: string | null;
  save: (key: string) => Promise<void>;
  clear: () => void;
};

export function ProviderCard(props: {
  provider: ProviderInfo;
  configured: boolean;
  credential: Credential;
  remove: () => void;
  busy: boolean;
}) {
  const settings = useSettings();
  const meta = localMeta(props.provider.id);
  const test = useEndpointTest();
  return (
    <div class={cardClass}>
      <div class="flex items-center gap-2">
        <ProviderIcon provider={props.provider.id} size={15} />
        <span class="text-[12.5px] font-medium">{props.provider.label}</span>
        <Show when={props.configured}>
          <Connected />
        </Show>
        <button
          type="button"
          onClick={() =>
            settings.submit(() => openUrl(props.provider.consoleUrl))
          }
          class="ml-auto inline-flex items-center gap-0.5 text-[10.5px] text-muted-foreground transition-colors hover:text-foreground"
        >
          {meta ? "Docs" : "Get key"}
          <Icon icon={ArrowUpRight01Icon} size={11} strokeWidth={1.75} />
        </button>
        <RemoveButton
          label="Remove provider"
          onClick={props.remove}
          disabled={props.busy}
        />
      </div>

      <Show
        when={meta}
        keyed
        fallback={
          <KeyEditor
            provider={props.provider}
            masked={props.credential.masked}
            save={props.credential.save}
            busy={props.busy}
          />
        }
      >
        {(config) => (
          <>
            <span class="text-[10.5px] leading-relaxed text-muted-foreground">
              {config.description}
            </span>
            <div class="mt-0.5 flex flex-col gap-2.5">
              <Show when={config.url} keyed>
                {(field) => (
                  <EndpointUrl
                    value={settings.prefs[field]}
                    placeholder={config.urlPlaceholder}
                    save={(value) => settings.update({ [field]: value })}
                    test={test}
                  />
                )}
              </Show>
              <FieldRow label="Model ID">
                <ModelInput
                  label="Model ID"
                  value={settings.prefs[config.model]}
                  placeholder={config.modelPlaceholder}
                  save={(value) =>
                    settings.update({
                      [config.model]: value,
                    } satisfies SettingsPatch_Deserialize)
                  }
                />
              </FieldRow>
              <Show when={props.provider.id === "openrouter"}>
                <FieldRow label="API key">
                  <KeyEditor
                    masked={props.credential.masked}
                    save={props.credential.save}
                    clear={props.credential.clear}
                    busy={props.busy}
                  />
                </FieldRow>
              </Show>
              <EndpointTestStatus test={test} />
              <Show when={!settings.prefs[config.model].trim()}>
                <p class="text-[10.5px] leading-relaxed text-muted-foreground">
                  {config.hint}
                </p>
              </Show>
            </div>
          </>
        )}
      </Show>
    </div>
  );
}

export function EndpointCard(props: {
  endpoint: CustomEndpoint;
  credential: Credential;
  save: (edit: EndpointEdit) => Promise<void>;
  remove: () => void;
  busy: boolean;
}) {
  const [expanded, setExpanded] = createSignal(
    untrack(() =>
      props.endpoint.bedrock
        ? !endpointConfigured(props.endpoint)
        : !props.endpoint.baseURL.trim(),
    ),
  );
  const test = useEndpointTest();
  return (
    <div class="flex flex-col rounded-lg border border-border/60 bg-card/60">
      <div class="flex items-center gap-2 px-3 py-2">
        <button
          type="button"
          aria-expanded={expanded() ? "true" : "false"}
          onClick={() => setExpanded((open) => !open)}
          class="flex min-w-0 flex-1 items-center gap-2 text-left"
        >
          <Icon
            icon={ChevronDown}
            size={12}
            strokeWidth={2}
            class={`shrink-0 text-muted-foreground/60 transition-transform ${expanded() ? "" : "-rotate-90"}`}
          />
          <ProviderIcon provider="openai-compatible" size={15} />
          <span class="truncate text-[12.5px] font-medium">
            {props.endpoint.name ||
              (props.endpoint.bedrock ? "Amazon Bedrock" : "OpenAI Compatible")}
          </span>
          <Show when={props.endpoint.modelId.trim()}>
            <span class="truncate font-mono text-[10.5px] text-muted-foreground">
              {props.endpoint.modelId}
            </span>
          </Show>
          <Show
            when={!props.endpoint.bedrock && endpointConfigured(props.endpoint)}
          >
            <Connected />
          </Show>
        </button>
        <RemoveButton
          label="Remove endpoint"
          onClick={props.remove}
          disabled={props.busy}
        />
      </div>
      <Show when={expanded()}>
        <div class="flex flex-col gap-2.5 border-t border-border/40 px-3 py-2.5">
          <FieldRow label="Name">
            <ModelInput
              label="Name"
              value={props.endpoint.name}
              placeholder="My endpoint"
              save={(name) => props.save({ kind: "name", value: name })}
              class="h-8 flex-1 text-[12px] md:text-[12px]"
            />
          </FieldRow>
          <Show
            when={props.endpoint.bedrock}
            fallback={
              <EndpointUrl
                value={props.endpoint.baseURL}
                placeholder="https://api.example.com/v1"
                save={(baseURL) =>
                  props.save({ kind: "baseURL", value: baseURL })
                }
                test={test}
              />
            }
          >
            {(aws) => (
              <>
                <p class="text-[11px] text-muted-foreground">
                  Use a local AWS profile with keys in ~/.aws/credentials or
                  ~/.aws/config. SSO and role profiles are unsupported.
                </p>
                <FieldRow label="AWS profile">
                  <ModelInput
                    label="AWS profile"
                    value={aws().profile}
                    placeholder="work"
                    save={(value) => props.save({ kind: "awsProfile", value })}
                  />
                </FieldRow>
                <FieldRow label="AWS Region">
                  <ModelInput
                    label="AWS Region"
                    value={aws().region}
                    placeholder="us-east-1"
                    save={(value) => props.save({ kind: "awsRegion", value })}
                  />
                </FieldRow>
              </>
            )}
          </Show>
          <FieldRow label="Model ID">
            <ModelInput
              label="Model ID"
              value={props.endpoint.modelId}
              placeholder={
                props.endpoint.bedrock
                  ? "openai.gpt-oss-20b-1:0"
                  : "gpt-4o, qwen3-max, glm-4.6, …"
              }
              save={(modelId) =>
                props.save({ kind: "modelId", value: modelId })
              }
            />
          </FieldRow>
          <FieldRow label="Context">
            <div class="flex flex-1 items-center gap-1.5">
              <ModelInput
                label="Context"
                value={String(props.endpoint.contextLimit ?? "")}
                placeholder="128000"
                save={(value) => {
                  const limit = Number(value);
                  if (!Number.isInteger(limit) || limit < 1000)
                    return Promise.reject(
                      new Error("Enter a whole number of at least 1000."),
                    );
                  return props.save({ kind: "contextLimit", value: limit });
                }}
                numeric
                class="h-8 w-28 font-mono text-[12px] md:text-[12px]"
              />
              <span class="text-[10.5px] text-muted-foreground">tokens</span>
            </div>
          </FieldRow>
          <Show when={!props.endpoint.bedrock}>
            <FieldRow label="API key">
              <KeyEditor
                masked={props.credential.masked}
                save={props.credential.save}
                clear={props.credential.clear}
                busy={props.busy}
              />
            </FieldRow>
            <EndpointTestStatus test={test} />
          </Show>
        </div>
      </Show>
    </div>
  );
}
