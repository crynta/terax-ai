import type { Settings_Serialize } from "@/core/commands";
import { listenProviderKeysChanged } from "@/core/providerKeys";
import { commands } from "@/core/settingsBindings";
import {
  KEYRING_SERVICE,
  PROVIDERS,
  type ProviderId,
  providerNeedsKey,
} from "@/features/chat";
import { createSignal, onCleanup } from "solid-js";

export function providerAvailability(
  native: boolean,
  settings: () => Settings_Serialize | undefined,
  onError: (reason: unknown) => void,
) {
  const [keys, setKeys] = createSignal<ReadonlySet<ProviderId>>();
  if (native) {
    const providers = PROVIDERS.filter(({ id }) => providerNeedsKey(id));
    let revision = 0;
    async function refresh() {
      const current = ++revision;
      try {
        const masks = await commands.settingsKeyMasks(
          KEYRING_SERVICE,
          providers.map((provider) => provider.keyringAccount),
        );
        if (current === revision)
          setKeys(
            new Set(
              providers
                .filter((_, index) => !!masks[index])
                .map(({ id }) => id),
            ),
          );
      } catch (reason) {
        if (current === revision) {
          setKeys((previous) => previous ?? new Set<ProviderId>());
          onError(reason);
        }
      }
    }
    const stop = listenProviderKeysChanged(refresh);
    void refresh();
    onCleanup(() => {
      ++revision;
      stop();
    });
  }
  function configured() {
    const prefs = settings();
    if (keys()?.size) return true;
    if (!prefs) return false;
    return !!(
      (prefs.lmstudioBaseURL?.trim() && prefs.lmstudioModelId?.trim()) ||
      (prefs.ollamaBaseURL?.trim() && prefs.ollamaModelId?.trim()) ||
      (prefs.mlxBaseURL?.trim() && prefs.mlxModelId?.trim()) ||
      (prefs.openaiCompatibleBaseURL?.trim() &&
        prefs.openaiCompatibleModelId?.trim()) ||
      prefs.customEndpoints?.some((e) => e.baseURL.trim() && e.modelId.trim())
    );
  }
  return {
    configured,
    ready: () => !native || (!!settings() && keys() !== undefined),
    available: (id: ProviderId) => !providerNeedsKey(id) || !!keys()?.has(id),
  };
}
