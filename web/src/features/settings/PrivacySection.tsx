import { IS_LINUX } from "@/core/platform";
import { Button } from "@/ui/button";
import { FactRow, SectionHeader, SettingGroup, SettingRow } from "./form";
import { useNavigate } from "./navigation";
import { ToggleRow } from "./preferences/controls";

export function PrivacySection() {
  const navigate = useNavigate();
  return (
    <div class="flex flex-col gap-6">
      <SectionHeader
        title="Privacy"
        description="No account and no telemetry."
      />
      <SettingGroup title="Sessions">
        <ToggleRow field="showExternalSessions" />
        <FactRow
          setting="privacy.reads"
          description="Title, folder, branch and time of each session, while the Agents list is open. It stays on this computer."
        />
      </SettingGroup>
      <SettingGroup title="Keys and network">
        <SettingRow
          setting="privacy.keys"
          description={
            IS_LINUX
              ? "In a file only you can read."
              : "In the keychain of your system."
          }
        >
          <Button
            variant="outline"
            size="sm"
            onClick={() => navigate("models", "models.providers")}
          >
            Open keys
          </Button>
        </SettingRow>
        <FactRow
          setting="privacy.network"
          description="Terax itself only checks for updates. Ask Terax, code completion and voice send to the provider you chose. Agents talk to their own services."
        />
      </SettingGroup>
    </div>
  );
}
