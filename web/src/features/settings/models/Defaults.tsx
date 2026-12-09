import { menuRow } from "@/ui/menuStyles";
import { cn } from "@/core/utils";
import { DropdownGroup, DropdownGroupLabel, DropdownItem } from "@/ui/Dropdown";
import { shortcutLabel } from "@/features/shortcuts";
import { Switch } from "@/ui/switch";
import {
  compatModelIdForEndpoint,
  DEFAULT_MODEL_ID,
  getAutocompleteEligibleModels,
  getCompatModelInfo,
  getProvider,
  isCompatModelId,
  MODELS,
  type ModelInfo,
  PROVIDERS,
  type ProviderId,
  providerNeedsKey,
} from "@/features/chat";
import { createMemo, For, Show } from "solid-js";
import { useSettings } from "../form";
import { PreferenceSelect } from "../preferences/controls";
import { cardClass, FieldRow, ModelMenu } from "./controls";
import { ProviderIcon } from "./ProviderIcon";

const ELIGIBLE = getAutocompleteEligibleModels();
const DEFAULT_MODEL = MODELS.find((model) => model.id === DEFAULT_MODEL_ID);

function Summary(props: { model: ModelInfo | undefined }) {
  return (
    <Show when={props.model} fallback="Select model">
      {(model) => (
        <span class="flex items-center gap-2 truncate">
          <ProviderIcon provider={model().provider} size={13} />
          <span class="truncate">{model().label}</span>
          <span class="text-muted-foreground">· {model().hint}</span>
        </span>
      )}
    </Show>
  );
}

function ModelOptions(props: {
  models: readonly ModelInfo[];
  configured: ReadonlySet<ProviderId>;
  selected: string;
  onSelect: (model: ModelInfo) => void;
}) {
  return (
    <div class="max-h-72 overflow-y-auto overscroll-contain pr-1">
      <For each={PROVIDERS}>
        {(provider) => {
          const models = createMemo(() =>
            props.models.filter((model) => model.provider === provider.id),
          );
          const connected = () => props.configured.has(provider.id);
          return (
            <Show when={models().length > 0}>
              <DropdownGroup class="px-1 pt-1.5 first:pt-1">
                <DropdownGroupLabel class="mb-0.5 flex items-center gap-1.5 px-2 text-[10px] font-medium tracking-wide text-muted-foreground uppercase">
                  <ProviderIcon provider={provider.id} size={11} />
                  <span>{provider.label}</span>
                  <Show when={!connected()}>
                    <span class="ml-auto text-[9.5px] normal-case tracking-normal text-muted-foreground/70">
                      not connected
                    </span>
                  </Show>
                </DropdownGroupLabel>
                <For each={models()}>
                  {(model) => (
                    <DropdownItem
                      as="button"
                      type="button"
                      disabled={!connected()}
                      class={cn(
                        menuRow,
                        "items-start gap-2 text-[12px]",
                        model.id === props.selected && "bg-accent/50",
                      )}
                      onSelect={() => props.onSelect(model)}
                    >
                      <span class="flex flex-1 flex-col">
                        <span>{model.label}</span>
                        <span class="text-[10px] text-muted-foreground">
                          {model.description}
                        </span>
                      </span>
                    </DropdownItem>
                  )}
                </For>
              </DropdownGroup>
            </Show>
          );
        }}
      </For>
    </div>
  );
}

export function Defaults(props: { configured: ReadonlySet<ProviderId> }) {
  const settings = useSettings();
  const prefs = () => settings.prefs;
  const endpoints = createMemo(() =>
    prefs().customEndpoints.map(({ contextLimit, ...endpoint }) => ({
      ...endpoint,
      contextLimit: contextLimit ?? 128_000,
    })),
  );
  const compatible = createMemo(() =>
    endpoints()
      .filter((endpoint) => endpoint.baseURL.trim() && endpoint.modelId.trim())
      .map((endpoint) =>
        getCompatModelInfo(compatModelIdForEndpoint(endpoint.id), endpoints()),
      ),
  );
  const defaults = createMemo(() => [
    ...MODELS.filter((model) => props.configured.has(model.provider)),
    ...compatible(),
  ]);
  const autoModels = createMemo(() => [
    ...ELIGIBLE,
    ...MODELS.filter(
      (model) =>
        !providerNeedsKey(model.provider) &&
        model.provider !== "openai-compatible" &&
        props.configured.has(model.provider),
    ),
    ...compatible(),
  ]);
  const configuredWithEndpoints = createMemo(
    () => new Set([...props.configured, "openai-compatible" as const]),
  );
  const currentAuto = createMemo(() => {
    const provider = prefs().autocompleteProvider;
    const id = prefs().autocompleteModelId;
    if (provider === "openai-compatible" && isCompatModelId(id)) {
      return getCompatModelInfo(id, endpoints());
    }
    if (!providerNeedsKey(provider))
      return MODELS.find((model) => model.provider === provider) ?? ELIGIBLE[0];
    return (
      MODELS.find((model) => model.provider === provider && model.id === id) ??
      MODELS.find((model) => model.id === id) ??
      ELIGIBLE[0]
    );
  });
  const put = (patch: Parameters<typeof settings.update>[0]) =>
    void settings.update(patch).catch(() => {});
  return (
    <div class="flex flex-col gap-3">
      <span class="text-[11px] font-medium tracking-tight text-muted-foreground">
        Defaults
      </span>
      <div class={`${cardClass} gap-2.5`}>
        <FieldRow label="Chat model">
          <ModelMenu
            label="Chat model"
            disabled={!defaults().length}
            summary={
              <Summary
                model={
                  [...MODELS, ...compatible()].find(
                    (model) => model.id === prefs().defaultModelId,
                  ) ?? DEFAULT_MODEL
                }
              />
            }
          >
            {(close) => (
              <ModelOptions
                models={defaults()}
                configured={configuredWithEndpoints()}
                selected={prefs().defaultModelId}
                onSelect={(model) => {
                  put({ defaultModelId: model.id });
                  close();
                }}
              />
            )}
          </ModelMenu>
        </FieldRow>
        <FieldRow label="Autocomplete">
          <div class="flex flex-1 items-center gap-2">
            <Switch
              aria-label="Autocomplete"
              checked={prefs().autocompleteEnabled}
              onCheckedChange={(autocompleteEnabled) =>
                put({ autocompleteEnabled })
              }
            />
            <ModelMenu
              label="Autocomplete model"
              disabled={!prefs().autocompleteEnabled}
              summary={<Summary model={currentAuto()} />}
            >
              {(close) => (
                <ModelOptions
                  models={autoModels()}
                  configured={configuredWithEndpoints()}
                  selected={prefs().autocompleteModelId}
                  onSelect={(model) => {
                    const keep =
                      providerNeedsKey(model.provider) ||
                      model.provider === "openai-compatible";
                    put({
                      autocompleteProvider: model.provider,
                      autocompleteModelId: keep ? model.id : "",
                    });
                    close();
                  }}
                />
              )}
            </ModelMenu>
          </div>
        </FieldRow>
        <Show when={prefs().autocompleteEnabled}>
          <FieldRow label="Trigger">
            <PreferenceSelect
              label="Trigger"
              value={prefs().autocompleteTrigger}
              class="w-full text-[11.5px]"
              itemClass="text-sm"
              choices={[
                ["auto", "Automatic (as you type)"],
                [
                  "manual",
                  `Manual (${shortcutLabel("editor.aiComplete", prefs().shortcuts) || "shortcut"})`,
                ],
              ]}
              onChange={(autocompleteTrigger) =>
                settings.update({ autocompleteTrigger })
              }
            />
          </FieldRow>
          <Show
            when={
              providerNeedsKey(prefs().autocompleteProvider) &&
              !props.configured.has(prefs().autocompleteProvider)
            }
          >
            <p class="pl-19 text-[10.5px] text-muted-foreground">
              {getProvider(prefs().autocompleteProvider).label} isn't connected
              — add it below.
            </p>
          </Show>
        </Show>
      </div>
    </div>
  );
}
