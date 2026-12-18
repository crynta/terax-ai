import type { SettingsTab } from "@/modules/settings/openSettingsWindow";
import { SettingsEmbeddedProvider } from "./settingsHost";
import { SettingsContent, SettingsNav } from "./SettingsSections";

/** Settings as a main-window tab. Theme, toaster and preferences come from the
 *  main window, and the active section lives in the tab so reopening Settings
 *  can switch it. */
export default function EmbeddedSettings({
  section,
  onSectionChange,
}: {
  section: SettingsTab;
  onSectionChange: (section: SettingsTab) => void;
}) {
  return (
    <SettingsEmbeddedProvider value>
      <div className="flex h-full flex-col overflow-hidden bg-background text-foreground select-none">
        <header className="flex h-11 shrink-0 items-center border-b border-border/60 px-3">
          <SettingsNav active={section} onChange={onSectionChange} />
        </header>
        <SettingsContent active={section} />
      </div>
    </SettingsEmbeddedProvider>
  );
}
