import {
  commands,
  type SettingsPatch_Deserialize,
  type ShellInfo,
  type ThemePref,
  type WslDistro,
} from "@/core/commands";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Switch } from "@/ui/switch";
import {
  ComputerIcon,
  Moon02Icon,
  Sun03Icon,
} from "@hugeicons/core-free-icons";
import { IS_MAC } from "@/core/platform";
import { cn } from "@/core/utils";
import type { OsNotificationResult } from "@/features/agents";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import { createSignal, For, onSettled, Show } from "solid-js";
import { SectionHeader, SettingGroup, SettingRow, useSettings } from "./form";
import {
  PreferenceInput,
  PreferenceSelect,
  ToggleRow,
} from "./preferences/controls";

const APPEARANCE = [
  ["system", "System", ComputerIcon],
  ["light", "Light", Sun03Icon],
  ["dark", "Dark", Moon02Icon],
] as const satisfies readonly (readonly [
  ThemePref,
  string,
  typeof ComputerIcon,
])[];
const FONT_SIZES = [10, 12, 13, 14, 15, 16, 18, 20, 22, 24];
const SCROLLBACK = [500, 1000, 2000, 5000, 10000, 25000];
const LETTER_SPACINGS = [-4, -3, -2, -1, 0, 1, 2, 3, 4];
const SCROLL_SPEEDS = [0.25, 0.5, 0.75, 1, 1.5, 2, 3, 4];

type NotificationTestState =
  | OsNotificationResult
  | "idle"
  | "waiting"
  | "sending";
const notificationTestInfo: Record<NotificationTestState, [string, string]> = {
  idle: ["Test in 2s", "Send a native test notification after two seconds"],
  waiting: [
    "Switch apps...",
    "Switch to another app to verify native delivery",
  ],
  sending: ["Sending...", "Send a native test notification after two seconds"],
  requested: ["Requested", "The native notification was requested"],
  denied: ["Blocked", "Notifications are disabled by the system"],
  failed: ["Failed", "Terax could not request a native notification"],
};

export function GeneralSection() {
  const settings = useSettings();
  const prefs = () => settings.prefs;
  const update = (patch: SettingsPatch_Deserialize) => settings.update(patch);
  const [shells, setShells] = createSignal<ShellInfo[]>([]);
  const [wslDistros, setWslDistros] = createSignal<WslDistro[]>([]);
  const [notificationTest, setNotificationTest] =
    createSignal<NotificationTestState>("idle");
  const [autostartBusy, setAutostartBusy] = createSignal(false);
  const notificationPending = () =>
    notificationTest() === "waiting" || notificationTest() === "sending";
  const zoomValue = () => prefs().zoomLevel ?? 1;
  let autostartChanged = false;

  onSettled(() => {
    let active = true;
    void isEnabled()
      .then((enabled) => {
        if (active && !autostartChanged && enabled !== prefs().autostart) {
          void update({ autostart: enabled }).catch(() => {});
        }
      })
      .catch(() => {});
    void commands
      .ptyListShells()
      .then((value) => {
        if (active) setShells(value);
      })
      .catch(() => {});
    void commands
      .wslListDistros()
      .then((value) => {
        if (active) setWslDistros(value);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  });

  const workspaceChoices = () => {
    const configured = prefs().defaultWorkspaceEnv;
    const choices: [string, string][] = [
      ["local", "Windows"],
      ...wslDistros().map(({ name }): [string, string] => [
        `wsl:${name}`,
        `WSL: ${name}`,
      ]),
    ];
    if (
      configured.startsWith("wsl:") &&
      !choices.some(([id]) => id === configured)
    ) {
      choices.push([configured, `${configured.slice(4)} (unavailable)`]);
    }
    return choices;
  };

  const testNotification = async () => {
    const sound = prefs().agentNotificationSound;
    setNotificationTest("waiting");
    await new Promise((resolve) => setTimeout(resolve, 2000));
    setNotificationTest("sending");
    try {
      const { testAgentOsNotification } = await import(
        "@/features/agents/lib/notify"
      );
      setNotificationTest(await testAgentOsNotification(sound));
    } catch {
      setNotificationTest("failed");
    }
  };

  return (
    <div class="flex flex-col gap-6">
      <SectionHeader
        title="General"
        description="Mode, terminal, and startup."
      />
      <SettingGroup title="Appearance">
        <div class="grid grid-cols-3 gap-2">
          <For each={APPEARANCE}>
            {([mode, label, icon]) => (
              <button
                type="button"
                aria-pressed={prefs().theme === mode ? "true" : "false"}
                onClick={() => void update({ theme: mode }).catch(() => {})}
                class={cn(
                  "group flex h-20 flex-col items-center justify-center gap-1.5 rounded-lg border bg-card transition-all",
                  prefs().theme === mode
                    ? "border-foreground/60 ring-1 ring-foreground/20"
                    : "border-border/60 hover:border-border",
                )}
              >
                <Icon icon={icon} size={18} strokeWidth={1.5} />
                <span class="text-[11.5px]">{label}</span>
              </button>
            )}
          </For>
        </div>
        <p class="text-[11px] text-muted-foreground">
          For theme, background and customization, see the{" "}
          <strong class="font-medium text-foreground">Themes</strong> tab.
        </p>
      </SettingGroup>

      <SettingGroup title="Zoom">
        <div class="flex flex-col gap-3 rounded-lg border border-border/60 p-3">
          <div class="flex justify-between gap-3 text-[11.5px] text-muted-foreground">
            <span>UI zoom level</span>
            <span class="tabular-nums text-[11px]">
              {Math.round(zoomValue() * 100)}%
            </span>
          </div>
          <input
            type="range"
            aria-label="UI zoom level"
            class="h-2 w-full cursor-pointer appearance-none rounded-full outline-none focus-visible:ring-3 focus-visible:ring-ring/30 [&::-webkit-slider-thumb]:h-4 [&::-webkit-slider-thumb]:w-6 [&::-webkit-slider-thumb]:appearance-none [&::-webkit-slider-thumb]:rounded-full [&::-webkit-slider-thumb]:bg-white [&::-webkit-slider-thumb]:shadow-md [&::-webkit-slider-thumb]:ring-1 [&::-webkit-slider-thumb]:ring-black/10"
            style={{
              background: `linear-gradient(to right, var(--primary) var(--zoom-fill), color-mix(in oklab, var(--input) 90%, transparent) var(--zoom-fill))`,
              "--zoom-fill": `calc(12px + (100% - 24px) * ${(zoomValue() - 0.5) / 1.5})`,
            }}
            min={0.5}
            max={2}
            step={0.05}
            value={zoomValue()}
            onInput={(event) => {
              const input = event.currentTarget;
              const value = input.valueAsNumber;
              void settings.update({ zoomLevel: value }).catch(() => {
                if (input.valueAsNumber === value)
                  input.valueAsNumber = zoomValue();
              });
            }}
          />
        </div>
      </SettingGroup>

      <SettingGroup title="Explorer">
        <ToggleRow
          label="Show hidden files"
          description="Include dot-prefixed files and folders (.env, .gitignore, .config) in the file explorer and search."
          field="showHidden"
        />
        <ToggleRow
          label="Git decorations"
          description="Tint changed files and dim gitignored entries in the file explorer."
          field="explorerGitDecorations"
        />
      </SettingGroup>

      <SettingGroup title="Terminal">
        <SettingRow
          label="Terminal renderer"
          description="Automatic and WebGPU draw with WebGPU and fall back to WebGL where the webview has none. WebGL is a compatibility mode: it uses more CPU and holds at most 12 visible panes per window. Applies to new terminals."
        >
          <PreferenceSelect
            label="Terminal renderer"
            class="h-9 w-36"
            value={prefs().terminalRenderer}
            choices={[
              ["auto", "Automatic"],
              ["webgpu", "WebGPU"],
              ["webgl", "WebGL"],
            ]}
            onChange={(terminalRenderer) => update({ terminalRenderer })}
          />
        </SettingRow>
        <ToggleRow
          label="Screen reader support"
          description="Expose terminal output as accessible text. Page Up and Page Down browse history when the output region is focused."
          field="terminalScreenReader"
        />
        <ToggleRow
          label="Cursor blinking"
          description="Blink the terminal cursor. Off by default for lower idle CPU, matching VS Code and the macOS terminal."
          field="terminalCursorBlink"
        />
        <SettingRow
          label="Cursor style"
          description="Shape of the terminal cursor."
        >
          <PreferenceSelect
            label="Cursor style"
            class="h-9"
            value={prefs().terminalCursorStyle}
            choices={[
              ["bar", "Bar"],
              ["block", "Block"],
              ["underline", "Underline"],
            ]}
            onChange={(terminalCursorStyle) => update({ terminalCursorStyle })}
          />
        </SettingRow>
        <SettingRow
          label="Font family"
          description={
            'Terminal font (e.g. "CaskaydiaCove Nerd Font Mono"). Icons render without a Nerd Font; leave blank to use an installed one when found.'
          }
        >
          <PreferenceInput
            label="Font family"
            class="w-48"
            value={prefs().terminalFontFamily}
            placeholder="Auto-detect"
            normalize={(value) => value.trim()}
            onCommit={(terminalFontFamily) =>
              settings.update({ terminalFontFamily })
            }
          />
        </SettingRow>
        <SettingRow
          label="Font weight"
          description="Thickness of terminal characters"
        >
          <PreferenceSelect
            label="Font weight"
            class="h-9"
            value={prefs().terminalFontWeight}
            choices={[
              ["normal", "Normal"],
              ["500", "Medium"],
              ["600", "Semi-Bold"],
              ["bold", "Bold"],
            ]}
            onChange={(terminalFontWeight) => update({ terminalFontWeight })}
          />
        </SettingRow>
        <SettingRow
          label="Integrated terminal shell"
          description={
            shells().find((shell) => shell.path === prefs().terminalShell)
              ?.integrated === false
              ? "Command blocks and directory tracking are unavailable for this shell."
              : wslDistros().length > 0
                ? "Shell for the integrated terminal. WSL spaces use the distro login shell. Existing tabs keep their shell."
                : "Shell for new terminal tabs. Existing tabs keep their shell."
          }
        >
          <PreferenceSelect
            label="Integrated terminal shell"
            class="h-9 w-40"
            value={prefs().terminalShell}
            choices={[
              ["", "Auto"],
              ...shells().map((shell) => [shell.path, shell.name] as const),
            ]}
            onChange={(terminalShell) => update({ terminalShell })}
          />
        </SettingRow>
        <Show
          when={
            wslDistros().length > 0 || prefs().defaultWorkspaceEnv !== "local"
          }
        >
          <SettingRow
            label="Workspace environment"
            description="Where new spaces run, terminal and AI agent alike: Windows or a WSL distro. Existing spaces keep theirs; switch any from the status bar."
          >
            <PreferenceSelect
              label="Workspace environment"
              class="h-9 w-40"
              value={prefs().defaultWorkspaceEnv}
              choices={workspaceChoices()}
              onChange={(defaultWorkspaceEnv) =>
                update({ defaultWorkspaceEnv })
              }
            />
          </SettingRow>
        </Show>
        <SettingRow
          label="Letter spacing"
          description="Extra horizontal space between characters (px). Use negative values to tighten Nerd Fonts."
        >
          <PreferenceSelect
            label="Letter spacing"
            value={prefs().terminalLetterSpacing ?? 0}
            choices={LETTER_SPACINGS.map((value) => [
              value,
              `${value > 0 ? "+" : ""}${value} px`,
            ])}
            onChange={(terminalLetterSpacing) =>
              update({ terminalLetterSpacing })
            }
          />
        </SettingRow>
        <SettingRow label="Font size" description="Terminal text size.">
          <PreferenceSelect
            label="Font size"
            value={prefs().terminalFontSize ?? 14}
            choices={FONT_SIZES.map((size) => [size, `${size} px`])}
            onChange={(terminalFontSize) => update({ terminalFontSize })}
          />
        </SettingRow>
        <SettingRow
          label="Scrollback"
          description="Lines of history kept per terminal. Higher uses more RAM (~3 KB / line)."
        >
          <PreferenceSelect
            label="Scrollback"
            class="w-36"
            value={prefs().terminalScrollback}
            choices={SCROLLBACK.map((lines) => [
              lines,
              `${lines.toLocaleString()} lines`,
            ])}
            onChange={(terminalScrollback) => update({ terminalScrollback })}
          />
        </SettingRow>
        <Show when={IS_MAC}>
          <SettingRow
            label="Option as Alt"
            description="Send Option as Alt (Meta) so readline and editor shortcuts like Option+B and Option+F work. Off types the characters Option produces. Keys are matched by their position on a US keyboard, so layouts that type other letters on those keys are not followed."
          >
            <PreferenceSelect
              label="Option as Alt"
              class="w-36"
              value={prefs().terminalMacOptionAsAlt}
              choices={[
                ["off", "Off"],
                ["left", "Left Option"],
                ["right", "Right Option"],
                ["both", "Both"],
              ]}
              onChange={(terminalMacOptionAsAlt) =>
                update({ terminalMacOptionAsAlt })
              }
            />
          </SettingRow>
        </Show>
        <SettingRow
          label="Scroll speed"
          description="Lines per wheel or trackpad movement, for history and for programs that read the mouse wheel."
        >
          <PreferenceSelect
            label="Scroll speed"
            value={prefs().terminalScrollSpeed ?? 1}
            choices={[
              ...new Set([...SCROLL_SPEEDS, prefs().terminalScrollSpeed ?? 1]),
            ]
              .sort((a, b) => a - b)
              .map((value) => [value, `${value}x`])}
            onChange={(terminalScrollSpeed) => update({ terminalScrollSpeed })}
          />
        </SettingRow>
        <ToggleRow
          label="Confirm before killing a running process"
          description="Ask before closing a terminal tab or quitting while a command is still running. Unsaved editor changes are always confirmed."
          field="confirmCloseRunningTerminal"
        />
      </SettingGroup>

      <SettingGroup title="Agents">
        <SettingRow
          label="Coding agent notifications"
          description="Alert when a coding agent needs your input or finishes. Native notification when Terax is unfocused, in-app otherwise."
        >
          <div class="flex items-center gap-2">
            <Button
              type="button"
              variant="outline"
              size="xs"
              disabled={!prefs().agentNotifications || notificationPending()}
              title={notificationTestInfo[notificationTest()][1]}
              onClick={() => void testNotification()}
            >
              {notificationTestInfo[notificationTest()][0]}
            </Button>
            <Switch
              aria-label="Coding agent notifications"
              checked={prefs().agentNotifications}
              disabled={notificationPending()}
              onCheckedChange={(agentNotifications) => {
                setNotificationTest("idle");
                void update({ agentNotifications }).catch(() => {});
              }}
            />
          </div>
        </SettingRow>
        <ToggleRow
          label="Notification sound"
          description="Play a sound with agent notifications and in-app alerts."
          field="agentNotificationSound"
          disabled={!prefs().agentNotifications}
        />
      </SettingGroup>

      <SettingGroup title="Startup">
        <SettingRow
          label="Launch at login"
          description="Open Terax automatically when you sign in."
        >
          <Switch
            aria-label="Launch at login"
            checked={prefs().autostart}
            disabled={autostartBusy()}
            onCheckedChange={(autostart) => {
              autostartChanged = true;
              setAutostartBusy(true);
              settings.submit(async () => {
                try {
                  await (autostart ? enable() : disable());
                  await settings.update({ autostart }, undefined, null);
                } finally {
                  setAutostartBusy(false);
                }
              });
            }}
          />
        </SettingRow>
        <ToggleRow
          label="Restore window position & size"
          description="Reopen the main window where you left it. Applies on next launch."
          field="restoreWindowState"
        />
      </SettingGroup>
    </div>
  );
}
