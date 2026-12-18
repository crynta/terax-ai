import { Toaster } from "@/components/ui/sonner";
import { WindowControls } from "@/components/WindowControls";
import { IS_MAC, USE_CUSTOM_WINDOW_CONTROLS } from "@/lib/platform";
import { parseSettingsSection } from "@/modules/settings/openSettings";
import type { SettingsTab } from "@/modules/settings/openSettingsWindow";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { WindowActivityBridge } from "@/modules/theme";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { useEffect, useState } from "react";
import { SettingsContent, SettingsNav } from "./SettingsSections";

function readInitialTab(): SettingsTab {
  if (typeof window === "undefined") return "general";
  const url = new URL(window.location.href);
  return parseSettingsSection(url.searchParams.get("tab")) ?? "general";
}

/** Standalone Settings window (settings.html). The main window shows the same
 *  sections as a tab through `EmbeddedSettings`. */
export function SettingsApp({
  onFirstCommit,
}: {
  onFirstCommit?: () => void;
} = {}) {
  const [active, setActive] = useState<SettingsTab>(readInitialTab);
  const init = usePreferencesStore((s) => s.init);

  useEffect(() => {
    void init();
  }, [init]);

  const [firstCommit] = useState(() => onFirstCommit);
  useEffect(() => {
    firstCommit?.();
  }, [firstCommit]);

  useEffect(() => {
    const unlistenPromise = getCurrentWebviewWindow().listen<string>(
      "terax:settings-tab",
      (e) => {
        const section = parseSettingsSection(e.payload);
        if (section) setActive(section);
      },
    );
    return () => {
      void unlistenPromise.then((un) => un());
    };
  }, []);

  return (
    <div className="flex h-screen flex-col overflow-hidden bg-background text-foreground select-none">
      <header
        data-tauri-drag-region
        className={`flex h-11 shrink-0 items-center border-b border-border/60 bg-card/60 ${
          IS_MAC ? "pr-3 pl-22" : "pr-0 pl-3"
        }`}
      >
        <SettingsNav active={active} onChange={setActive} dragRegion />
        {USE_CUSTOM_WINDOW_CONTROLS && <WindowControls closeOnly />}
      </header>
      <WindowActivityBridge />
      <Toaster position="bottom-right" />
      <SettingsContent active={active} />
    </div>
  );
}
