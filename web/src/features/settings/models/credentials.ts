import { commands } from "@/core/commands";
import { commands as settingsCommands } from "@/core/settingsBindings";
import { KEYRING_SERVICE } from "@shared/modules/ai/config";
import { emit } from "@tauri-apps/api/event";
import { createEffect, createSignal } from "solid-js";
import { useSettings } from "../form";

export function endpointAccount(id: string) {
  return `compat-${id}-api-key`;
}

function mask(key: string | null): string | null {
  if (!key) return null;
  const characters = [...key];
  if (characters.length <= 8) return "•".repeat(characters.length);
  return `${characters.slice(0, 4).join("")}••••••••${characters.slice(-4).join("")}`;
}

export function useCredentials(accounts: () => string) {
  const settings = useSettings();
  const [masks, setMasks] = createSignal<Record<string, string | null>>({});
  const [ready, setReady] = createSignal(false);
  const revisions = new Map<string, number>();

  createEffect(accounts, (signature) => {
    const requested: string[] = JSON.parse(signature);
    const current = masks();
    const names = requested.filter((name) => !Object.hasOwn(current, name));
    if (names.length === 0) return;
    const versions = names.map((name) => revisions.get(name));
    let active = true;
    void settings.run(async () => {
      try {
        const credentials = await settingsCommands.settingsKeyMasks(
          KEYRING_SERVICE,
          names,
        );
        if (!active) return;
        const received = Object.fromEntries(
          names.flatMap((name, index) =>
            revisions.get(name) === versions[index]
              ? [[name, credentials[index] ?? null]]
              : [],
          ),
        );
        setMasks((previous) => ({ ...previous, ...received }));
      } finally {
        if (active) setReady(true);
      }
    });
    return () => {
      active = false;
    };
  });

  const change = async (account: string, value: string | null) => {
    if (value === null) await commands.secretsDelete(KEYRING_SERVICE, account);
    else await commands.secretsSet(KEYRING_SERVICE, account, value);
    revisions.set(account, (revisions.get(account) ?? 0) + 1);
    const masked = mask(value);
    setMasks((prev) => ({ ...prev, [account]: masked }));
  };

  return {
    ready,
    // The React window still listens to the cross-window keyring notification.
    notify: () => emit("terax://ai-keys-changed"),
    masked: (account: string) => masks()[account] ?? null,
    save: (account: string, value: string) => change(account, value),
    clear: (account: string) => change(account, null),
  };
}
