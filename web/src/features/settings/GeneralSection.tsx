import { Switch } from "@/ui/switch";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import { createSignal, onSettled } from "solid-js";
import { AboutGroups } from "./AboutSection";
import { SectionHeader, SettingGroup, SettingRow, useSettings } from "./form";
import { ToggleRow } from "./preferences/controls";

export function GeneralSection() {
  const settings = useSettings();
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  let changed = false;
  onSettled(() => {
    let active = true;
    void isEnabled()
      .then((enabled) => {
        if (active && !changed && enabled !== settings.prefs.autostart)
          void settings.update({ autostart: enabled }).catch(() => {});
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  });
  const change = (autostart: boolean) => {
    changed = true;
    setBusy(true);
    setError("");
    settings.submit(async () => {
      try {
        await (autostart ? enable() : disable());
        await settings.update({ autostart }, undefined, null);
      } finally {
        setBusy(false);
      }
    }, setError);
  };

  return (
    <div class="flex flex-col gap-6">
      <SectionHeader title="General" />
      <SettingGroup title="Startup and windows">
        <SettingRow setting="autostart" error={error()}>
          <Switch
            aria-label="Open at login"
            checked={settings.prefs.autostart}
            disabled={busy()}
            onCheckedChange={change}
          />
        </SettingRow>
        <ToggleRow field="restoreWindowState" />
        <ToggleRow field="confirmCloseRunningTerminal" />
      </SettingGroup>
      <AboutGroups />
    </div>
  );
}
