import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { cn } from "@/lib/utils";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { Switch } from "@/components/ui/switch";
import {
  clampNotifySeconds,
  setAiRemoteToolsReadOnly,
  setNotifyLongCommandsSeconds,
  PANE_GAPS,
  type PaneGap,
  setPaneFrames,
  setPaneGap,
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
  const paneFrames = usePreferencesStore((s) => s.paneFrames);
  const paneGap = usePreferencesStore((s) => s.paneGap);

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
          title="Pane frames"
          description="Terminal panes are framed cards with a header showing the agent or terminal, its folder and status. Hover a header to split, zoom or close the pane, or drag its grip onto another pane to move it."
        >
          <Switch
            checked={paneFrames}
            onCheckedChange={(v) => void setPaneFrames(v)}
          />
        </SettingRow>
        <SettingRow
          title="Pane gaps"
          description="Space between split panes. Off joins them into one sheet with thin dividers."
        >
          <PaneGapPicker
            value={paneGap}
            disabled={!paneFrames}
            onChange={(v) => void setPaneGap(v)}
          />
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

const PANE_GAP_LABELS: Record<PaneGap, string> = {
  off: "Off",
  "4": "4",
  "8": "8",
  "12": "12",
};

function PaneGapPicker({
  value,
  disabled,
  onChange,
}: {
  value: PaneGap;
  disabled: boolean;
  onChange: (value: PaneGap) => void;
}) {
  return (
    <div
      role="radiogroup"
      aria-label="Pane gaps"
      aria-disabled={disabled}
      className={cn(
        "flex shrink-0 items-center gap-0.5 rounded-lg border border-border p-0.5",
        disabled && "pointer-events-none opacity-50",
      )}
    >
      {PANE_GAPS.map((gap) => {
        const selected = gap === value;
        return (
          // biome-ignore lint/a11y/useSemanticElements: a segmented control, not native radios
          <button
            key={gap}
            type="button"
            role="radio"
            aria-checked={selected}
            disabled={disabled}
            onClick={() => onChange(gap)}
            className={cn(
              "h-7 min-w-9 rounded-md px-2.5 text-[12px] tabular-nums outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring/40",
              selected
                ? "bg-accent font-medium text-foreground shadow-[inset_0_0_0_1px_var(--border)]"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            {PANE_GAP_LABELS[gap]}
          </button>
        );
      })}
    </div>
  );
}
