import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { Switch } from "@/components/ui/switch";
import {
  clampNotifySeconds,
  setAiRemoteToolsReadOnly,
  setNotifyLongCommandsSeconds,
  setTerminalClickToMoveCursor,
  setLaunchCommandFiles,
  setSshRemoteShellIntegration,
  setTerminalDefaultMode,
  type TerminalDefaultMode,
} from "@/modules/settings/store";
import { SectionHeader } from "../components/SectionHeader";
import { SettingRow } from "../components/SettingRow";

const NEW_TAB_MODES: { value: TerminalDefaultMode; label: string }[] = [
  { value: "classic", label: "Classic" },
  { value: "blocks", label: "Blocks" },
];

export function ForkSection() {
  const newTabMode = usePreferencesStore((s) => s.terminalDefaultMode);
  const launchCommandFiles = usePreferencesStore((s) => s.launchCommandFiles);
  const clickToMoveCursor = usePreferencesStore(
    (s) => s.terminalClickToMoveCursor,
  );

  const aiRemoteReadOnly = usePreferencesStore((s) => s.aiRemoteToolsReadOnly);
  const notifySeconds = usePreferencesStore((s) => s.notifyLongCommandsSeconds);
  const remoteShellIntegration = usePreferencesStore(
    (s) => s.sshRemoteShellIntegration,
  );

  return (
    <div className="flex flex-col gap-6">
      <SectionHeader title="Fork" description="Fork-only behavior." />

      <div className="flex flex-col gap-2">
        <SettingRow
          title="New tab mode"
          description="Cmd+T opens this kind of tab and Cmd+Shift+T opens the other. Blocks tabs cannot be split into panes; when Blocks is the default, use Cmd+Shift+T to open a Classic tab for panes."
        >
          <Select
            value={newTabMode}
            onValueChange={(v) =>
              void setTerminalDefaultMode(v as TerminalDefaultMode)
            }
          >
            <SelectTrigger value={newTabMode} className="h-8 w-28 text-[12px]">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {NEW_TAB_MODES.map((m) => (
                <SelectItem
                  key={m.value}
                  value={m.value}
                  className="text-[12px]"
                >
                  {m.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </SettingRow>
        <SettingRow
          title="Command files from Finder"
          description="What happens when a .command or .tool file is opened with Terax from Finder."
        >
          <Select
            value={launchCommandFiles}
            onValueChange={(value) =>
              void setLaunchCommandFiles(value === "edit" ? "edit" : "run")
            }
          >
            <SelectTrigger className="h-8 w-36 text-[12px]">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="run">Run in terminal</SelectItem>
              <SelectItem value="edit">Open in editor</SelectItem>
            </SelectContent>
          </Select>
        </SettingRow>
        <SettingRow
          title="Click to move cursor"
          description="Click in the command line of a Classic tab to move the cursor there. Hold Option to move it without shell integration. Cmd+click opens a link inside the command line."
        >
          <Switch
            checked={clickToMoveCursor}
            onCheckedChange={(v) => void setTerminalClickToMoveCursor(v)}
          />
        </SettingRow>
        <SettingRow
          title="SSH shell integration"
          description="SSH terminals install small integration scripts in ~/.cache/terax/shell-integration on the server for cwd tracking and Blocks. Off starts the remote login shell as is. Applies to new SSH terminals."
        >
          <Switch
            checked={remoteShellIntegration}
            onCheckedChange={(v) => void setSshRemoteShellIntegration(v)}
          />
        </SettingRow>
        <SettingRow
          title="AI read-only on remote workspaces"
          description="In an SSH workspace the AI can read, list and search files but cannot write or edit them. Commands are never available there."
        >
          <Switch
            checked={aiRemoteReadOnly}
            onCheckedChange={(v) => void setAiRemoteToolsReadOnly(v)}
          />
        </SettingRow>
        <SettingRow
          title="Notify when a long command finishes"
          description="Seconds a command must run before Terax notifies you on completion while the window or tab is in the background. 0 turns it off. The notification shows the command, exit code and duration, never its output."
        >
          <Input
            type="number"
            min={0}
            step={5}
            value={notifySeconds}
            onChange={(e) =>
              void setNotifyLongCommandsSeconds(
                clampNotifySeconds(Number(e.target.value)),
              )
            }
            className="h-8 w-24 text-[12px]"
          />
        </SettingRow>
      </div>
    </div>
  );
}
