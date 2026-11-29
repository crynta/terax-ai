import {
  type EndpointEdit,
  commands as settingsCommands,
} from "@/core/settingsBindings";
import { Icon } from "@/ui/Icon";
import { Add01Icon } from "@hugeicons/core-free-icons";
import {
  PROVIDERS,
  type ProviderId,
  type ProviderInfo,
  providerNeedsKey,
  providerSupportsKey,
} from "@shared/modules/ai/config";
import { createMemo, createSignal, For, Show } from "solid-js";
import { SectionHeader, useSettings } from "./form";
import { ModelMenu } from "./models/controls";
import { endpointAccount, useCredentials } from "./models/credentials";
import { Defaults } from "./models/Defaults";
import { EndpointCard, localMeta, ProviderCard } from "./models/ProviderCards";
import { ProviderIcon } from "./models/ProviderIcon";
import { VoiceInput } from "./models/VoiceInput";

const PROVIDER_ACCOUNTS = PROVIDERS.filter((provider) =>
  providerSupportsKey(provider.id),
).map((provider) => provider.keyringAccount);
const ADDABLE = PROVIDERS.filter(
  (provider) => provider.id !== "openai-compatible",
);

function ProviderOption(props: {
  id: ProviderId;
  label: string;
  select: () => void;
}) {
  return (
    <button
      type="button"
      role="menuitem"
      class="flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-[12px] outline-none hover:bg-accent/50 focus-visible:bg-accent/50"
      onClick={props.select}
    >
      <ProviderIcon provider={props.id} size={13} />
      {props.label}
    </button>
  );
}

function AddProvider(props: {
  providers: readonly ProviderInfo[];
  add: (id: ProviderId) => void;
  addEndpoint: () => void;
}) {
  const cloud = createMemo(() =>
    props.providers.filter((provider) => providerNeedsKey(provider.id)),
  );
  const local = createMemo(() =>
    props.providers.filter((provider) => !providerNeedsKey(provider.id)),
  );
  return (
    <ModelMenu
      label="Add provider"
      align="end"
      class="min-w-55 p-1"
      triggerClass="h-7 gap-1.5 px-2.5 text-[11px]"
      summary={
        <>
          <Icon icon={Add01Icon} size={12} strokeWidth={2} /> Add provider
        </>
      }
    >
      {(close) => (
        <>
          <Show when={cloud().length}>
            <div class="px-2 text-[10px] tracking-wide text-muted-foreground uppercase">
              Cloud
            </div>
            <For each={cloud()}>
              {(provider) => (
                <ProviderOption
                  id={provider.id}
                  label={provider.label}
                  select={() => {
                    props.add(provider.id);
                    close();
                  }}
                />
              )}
            </For>
          </Show>
          <div class="px-2 text-[10px] tracking-wide text-muted-foreground uppercase">
            Local &amp; custom
          </div>
          <For each={local()}>
            {(provider) => (
              <ProviderOption
                id={provider.id}
                label={provider.label}
                select={() => {
                  props.add(provider.id);
                  close();
                }}
              />
            )}
          </For>
          <ProviderOption
            id="openai-compatible"
            label="OpenAI Compatible"
            select={() => {
              props.addEndpoint();
              close();
            }}
          />
        </>
      )}
    </ModelMenu>
  );
}

export function ModelsSection() {
  const settings = useSettings();
  const prefs = () => settings.prefs;
  const [adding, setAdding] = createSignal<ReadonlySet<ProviderId>>(new Set());
  const [busy, setBusy] = createSignal<ReadonlySet<string>>(new Set());
  const operations = new Set<string>();
  const credentials = useCredentials(() =>
    JSON.stringify([
      ...PROVIDER_ACCOUNTS,
      ...prefs()
        .customEndpoints.map((endpoint) => endpointAccount(endpoint.id))
        .sort(),
    ]),
  );

  const configured = createMemo(
    () =>
      new Set(
        PROVIDERS.filter(({ id, keyringAccount }) => {
          const meta = localMeta(id);
          if (id === "openai-compatible") {
            return !!(
              prefs().openaiCompatibleBaseURL.trim() &&
              prefs().openaiCompatibleModelId.trim()
            );
          }
          if (meta && !prefs()[meta.model].trim()) return false;
          return !providerNeedsKey(id) || !!credentials.masked(keyringAccount);
        }).map((provider) => provider.id),
      ),
  );
  const visible = createMemo(() =>
    ADDABLE.filter(({ id }) => configured().has(id) || adding().has(id)),
  );
  const addable = createMemo(() =>
    ADDABLE.filter((provider) => !visible().includes(provider)),
  );

  async function mutate(id: string, fn: () => Promise<unknown>) {
    if (operations.has(id)) return;
    operations.add(id);
    setBusy(new Set(operations));
    try {
      await fn();
    } finally {
      operations.delete(id);
      setBusy(new Set(operations));
    }
  }

  async function clearCredential(
    account: string,
    cleanup?: () => Promise<unknown>,
  ) {
    try {
      await credentials.clear(account);
    } catch (error) {
      throw new Error(`Could not remove credential. ${String(error)}`);
    }
    const failures: unknown[] = [];
    try {
      await cleanup?.();
    } catch (error) {
      failures.push(error);
    }
    try {
      await credentials.notify();
    } catch (error) {
      failures.push(error);
    }
    if (failures.length) {
      const details = failures.map((error) =>
        error && typeof error === "object" && "store" in error
          ? String(error.store)
          : String(error),
      );
      throw new Error(
        `Credential removed; settings may be incomplete. ${details.join(" ")}`,
      );
    }
  }

  function credential(id: string, account: string) {
    return {
      get masked() {
        return credentials.masked(account);
      },
      save: (value: string) =>
        mutate(id, async () => {
          await credentials.save(account, value);
          await settings.run(async () => {
            try {
              await credentials.notify();
            } catch (error) {
              throw new Error(
                `Credential saved. Could not notify other windows. ${String(error)}`,
              );
            }
          });
        }),
      clear: () =>
        void settings.run(() => mutate(id, () => clearCredential(account))),
    };
  }

  function removeProvider(provider: ProviderInfo) {
    const cleanup = async () => {
      const meta = localMeta(provider.id);
      if (meta) await settings.update({ [meta.model]: "" }, true);
      setAdding((current) => {
        const next = new Set(current);
        next.delete(provider.id);
        return next;
      });
    };
    return settings.run(() =>
      mutate(provider.id, () =>
        providerSupportsKey(provider.id)
          ? clearCredential(provider.keyringAccount, cleanup)
          : cleanup(),
      ),
    );
  }

  function editEndpoint(id: string, edit: EndpointEdit) {
    return settings.run(() =>
      settingsCommands.settingsEditEndpoint(id, edit, false),
    );
  }

  function removeEndpoint(id: string) {
    return settings.run(() =>
      mutate(id, () =>
        clearCredential(endpointAccount(id), () =>
          settingsCommands.settingsEditEndpoint(id, { kind: "remove" }, true),
        ),
      ),
    );
  }

  return (
    <Show
      when={credentials.ready()}
      fallback={<div class="text-[12px] text-muted-foreground">Loading…</div>}
    >
      <div class="flex flex-col gap-7">
        <SectionHeader
          title="Models"
          description="Connect the providers you use. Keys live in your OS keychain and are used only by Terax."
        />
        <Defaults configured={configured()} />
        <VoiceInput />
        <div class="flex flex-col gap-3">
          <div class="flex items-center justify-between">
            <span class="text-[11px] font-medium tracking-tight text-muted-foreground">
              Providers
            </span>
            <AddProvider
              providers={addable()}
              add={(id) => setAdding((current) => new Set(current).add(id))}
              addEndpoint={() =>
                void editEndpoint(crypto.randomUUID().slice(0, 8), {
                  kind: "add",
                })
              }
            />
          </div>
          <Show
            when={visible().length || prefs().customEndpoints.length}
            fallback={
              <div class="rounded-lg border border-dashed border-border/60 bg-card/40 px-4 py-8 text-center">
                <p class="text-[12px] text-muted-foreground">
                  No providers connected yet.
                </p>
                <p class="mt-0.5 text-[10.5px] text-muted-foreground/70">
                  Click "Add provider" to connect a cloud or local model source.
                </p>
              </div>
            }
          >
            <div class="flex flex-col gap-2">
              <For each={visible()}>
                {(provider) => (
                  <ProviderCard
                    provider={provider}
                    configured={configured().has(provider.id)}
                    credential={credential(
                      provider.id,
                      provider.keyringAccount,
                    )}
                    remove={() => void removeProvider(provider)}
                    busy={busy().has(provider.id)}
                  />
                )}
              </For>
              <For
                each={prefs().customEndpoints}
                keyed={(endpoint) => endpoint.id}
              >
                {(endpoint) => (
                  <EndpointCard
                    endpoint={endpoint()}
                    credential={credential(
                      endpoint().id,
                      endpointAccount(endpoint().id),
                    )}
                    save={(edit) => editEndpoint(endpoint().id, edit)}
                    remove={() => void removeEndpoint(endpoint().id)}
                    busy={busy().has(endpoint().id)}
                  />
                )}
              </For>
            </div>
          </Show>
        </div>
      </div>
    </Show>
  );
}
