import { MenuItem } from "@/ui/menu-items";
import { shortcutLabel } from "@/features/shortcuts";
import {
  compatModelIdForEndpoint,
  DEFAULT_MODEL_ID,
  getAutocompleteEligibleModels,
  getCompatModelInfo,
  getPickerModels,
  getProvider,
  isCompatModelId,
  MODELS,
  type ModelInfo,
  PROVIDERS,
  type ProviderId,
  providerNeedsKey,
} from "@/features/chat";
import { createMemo, For, Show } from "solid-js";
import { SettingGroup, SettingRow, useSettings } from "../form";
import { SelectRow, ToggleRow } from "../preferences/controls";
import { ModelMenu, pickerClass } from "./controls";
import { ProviderIcon } from "@/features/chat/ProviderIcon";

const ELIGIBLE = getAutocompleteEligibleModels();
const DEFAULT_MODEL = MODELS.find((model) => model.id === DEFAULT_MODEL_ID);

function Summary(props: { model: ModelInfo | undefined }) {
  return (
    <Show when={props.model} fallback="Choose a model">
      {(model) => (
        <span class="flex items-center gap-2 truncate">
          <ProviderIcon provider={model().provider} size={13} />
          <span class="truncate">
            {model().label}
            <span class="text-muted-foreground"> · {model().hint}</span>
          </span>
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
              <div class="px-1 pt-1.5 first:pt-1">
                <div class="mb-0.5 flex items-center gap-1.5 px-2 text-[10px] font-medium tracking-wide text-muted-foreground uppercase">
                  <ProviderIcon provider={provider.id} size={11} />
                  <span>{provider.label}</span>
                  <Show when={!connected()}>
                    <span class="ml-auto text-[9.5px] normal-case tracking-normal text-muted-foreground/70">
                      not connected
                    </span>
                  </Show>
                </div>
                <For each={models()}>
                  {(model) => (
                    <MenuItem
                      disabled={!connected()}
                      class={`flex-col items-start gap-0 text-[11.5px] ${model.id === props.selected ? "bg-accent/50" : ""}`}
                      onSelect={() => props.onSelect(model)}
                    >
                      <span>{model.label}</span>
                      <span class="text-[10px] text-muted-foreground">
                        {model.description}
                      </span>
                    </MenuItem>
                  )}
                </For>
              </div>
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
    ...getPickerModels().filter((model) =>
      props.configured.has(model.provider),
    ),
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
  const missingProvider = () => {
    const provider = prefs().autocompleteProvider;
    return providerNeedsKey(provider) && !props.configured.has(provider)
      ? `${getProvider(provider).label} is not connected. Add it below.`
      : undefined;
  };
  return (
    <>
      <SettingGroup title="Chat">
        <SettingRow
          setting="defaultModelId"
          description={
            defaults().length ? undefined : "Connect a provider below first."
          }
        >
          <ModelMenu
            label="Chat model"
            align="end"
            triggerClass={pickerClass}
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
            {() => (
              <ModelOptions
                models={defaults()}
                configured={configuredWithEndpoints()}
                selected={prefs().defaultModelId}
                onSelect={(model) => put({ defaultModelId: model.id })}
              />
            )}
          </ModelMenu>
        </SettingRow>
      </SettingGroup>
      <SettingGroup title="Code completion">
        <ToggleRow field="autocompleteEnabled" />
        <Show when={prefs().autocompleteEnabled}>
          <SettingRow
            setting="autocompleteModel"
            description={missingProvider()}
          >
            <ModelMenu
              label="Completion model"
              align="end"
              triggerClass={pickerClass}
              summary={<Summary model={currentAuto()} />}
            >
              {() => (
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
                  }}
                />
              )}
            </ModelMenu>
          </SettingRow>
          <SelectRow
            field="autocompleteTrigger"
            class="w-56"
            choices={[
              ["auto", "While I type"],
              [
                "manual",
                `With ${shortcutLabel("editor.aiComplete", prefs().shortcuts) || "a shortcut"}`,
              ],
            ]}
          />
        </Show>
      </SettingGroup>
    </>
  );
}
