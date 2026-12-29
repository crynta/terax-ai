import {
  type Backdrop,
  commands,
  type EditorTheme,
  type ThemePref,
} from "@/core/commands";
import { useTheme } from "@/features/theme";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Slider } from "@/ui/Slider";
import { ToggleGroup, ToggleGroupItem } from "@/ui/toggle-group";
import {
  ComputerIcon,
  Edit02Icon,
  Moon02Icon,
  PlusSignIcon,
  Sun03Icon,
} from "@hugeicons/core-free-icons";
import { listBuiltinThemes } from "@/features/theme/themes";
import { DEFAULT_THEME_ID, type Theme } from "@/features/theme";
import { validateTheme } from "@/features/theme";
import {
  createMemo,
  createSignal,
  flush,
  For,
  onCleanup,
  onSettled,
  Show,
} from "solid-js";
import { BackgroundSettings } from "./appearance/BackgroundSettings";
import {
  EDITOR_THEME_LABELS,
  EDITOR_THEME_MODE,
  editorThemes,
} from "./appearance/editorThemes";
import { handOffThemeEdit, removeThemeFile } from "./appearance/themeFiles";
import {
  SectionHeader,
  SettingGroup,
  SettingRow,
  SettingsError,
  useSettings,
} from "./form";
import { PreferenceSelect, ToggleRow } from "./preferences/controls";

const MODES = [
  ["system", "System", ComputerIcon],
  ["light", "Light", Sun03Icon],
  ["dark", "Dark", Moon02Icon],
] as const satisfies readonly (readonly [
  ThemePref,
  string,
  typeof ComputerIcon,
])[];
const percent = (value: number) => `${Math.round(value * 100)}%`;
const builtins = listBuiltinThemes();
const swatch = (theme: Theme, mode: "light" | "dark") =>
  (theme.variants[mode] ?? theme.variants.dark ?? theme.variants.light)?.colors;

export function AppearanceSection() {
  const settings = useSettings();
  const theme = useTheme();
  const [backdrop, setBackdrop] = createSignal<Backdrop>("none");
  const [importError, setImportError] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [pointer, setPointer] = createSignal<string>();
  const [focus, setFocus] = createSignal<string>();
  let themeInput!: HTMLInputElement;

  onSettled(() => {
    let alive = true;
    void commands.windowBackdropKind().then(
      (kind) => {
        if (alive) setBackdrop(kind);
      },
      () => undefined,
    );
    return () => {
      alive = false;
    };
  });

  onCleanup(() => theme?.previewThemeId(null));
  const mode = () => theme?.resolvedMode ?? "dark";
  const custom = () => theme?.customThemes ?? [];
  const themes = createMemo(() => [...builtins, ...custom()]);
  const sortedEditorThemes = createMemo(() => {
    const currentMode = mode();
    return [
      ...editorThemes.filter((id) => EDITOR_THEME_MODE[id] === currentMode),
      ...editorThemes.filter((id) => EDITOR_THEME_MODE[id] !== currentMode),
    ];
  });

  // Hover takes precedence over keyboard focus. Both are transient, so a
  // section switch or a failed save can always return to the topic selection.
  const preview = (id?: string) => theme?.previewThemeId(id ?? null);
  const submit = (
    action: () => Promise<void>,
    report?: (message: string) => void,
  ) => {
    // A second click or drop can arrive before Solid disables the controls.
    flush();
    if (busy()) return;
    setBusy(true);
    settings.submit(async () => {
      try {
        await action();
      } finally {
        setBusy(false);
      }
    }, report);
  };

  const importFiles = (files: File[]) => {
    if (!files.length) return;
    submit(async () => {
      setImportError("");
      for (const file of files) {
        try {
          const result = validateTheme(JSON.parse(await file.text()));
          if (!result.ok) throw new Error(result.error);
          await commands.themesCustomSave(result.theme, true);
          await settings.update({ themeId: result.theme.id }, undefined, null);
        } catch (error) {
          throw new Error(
            `${file.name}: ${error instanceof Error ? error.message : String(error)}`,
          );
        }
      }
    }, setImportError);
  };

  const edit = (request: Parameters<typeof handOffThemeEdit>[0]) =>
    submit(() => handOffThemeEdit(request));

  const remove = (id: string) =>
    submit(async () => {
      if (settings.prefs.themeId === id)
        await settings.update({ themeId: DEFAULT_THEME_ID }, undefined, null);
      preview();
      await commands.themesCustomDelete(id);
      await removeThemeFile(id);
    });

  return (
    <div class="flex flex-col gap-6">
      <SectionHeader title="Appearance" />
      <SettingGroup>
        <SettingRow setting="theme">
          <ToggleGroup
            type="single"
            spacing={0}
            aria-label="Light or dark"
            class="rounded-3xl bg-input/50 p-0.5"
            value={settings.prefs.theme}
            onValueChange={(value) => {
              if (value)
                void settings
                  .update({ theme: value as ThemePref })
                  .catch(() => {});
            }}
          >
            <For each={MODES}>
              {([value, label, icon]) => (
                <ToggleGroupItem
                  value={value}
                  class="h-7 gap-1.5 rounded-3xl! px-3 text-[12px] text-muted-foreground data-[state=on]:bg-background data-[state=on]:text-foreground dark:data-[state=on]:bg-accent"
                >
                  <Icon icon={icon} size={13} strokeWidth={1.75} />
                  {label}
                </ToggleGroupItem>
              )}
            </For>
          </ToggleGroup>
        </SettingRow>
        <SettingRow
          setting="zoomLevel"
          below={
            <Slider
              label="Interface size"
              hideLabel
              min={0.5}
              max={2}
              step={0.05}
              value={settings.prefs.zoomLevel ?? 1}
              revision={settings.prefs.revision}
              formatValue={percent}
              onValueChange={(zoomLevel) =>
                settings.updateWithRevision({ zoomLevel })
              }
            />
          }
        >
          <span class="text-[12px] text-muted-foreground tabular-nums">
            {percent(settings.prefs.zoomLevel ?? 1)}
          </span>
        </SettingRow>
        <SettingRow setting="editorTheme">
          <PreferenceSelect<EditorTheme>
            label="Code colors"
            value={settings.prefs.editorTheme}
            choices={[
              { value: "auto", label: "Automatic" },
              ...sortedEditorThemes().map((id, index) => ({
                value: id,
                label: EDITOR_THEME_LABELS[id],
                disabled: EDITOR_THEME_MODE[id] !== mode(),
                separatorBefore: index === 0,
              })),
            ]}
            onChange={(editorTheme) => settings.update({ editorTheme })}
          />
        </SettingRow>
        <Show when={backdrop() !== "none"}>
          <ToggleRow field="windowVibrancy" />
        </Show>
        <BackgroundSettings />
      </SettingGroup>
      {/* biome-ignore lint/a11y/noStaticElementInteractions: The file picker provides the keyboard alternative to drag and drop. */}
      <div
        data-setting="themeId"
        class="flex flex-col gap-2"
        onDragOver={(event) => event.preventDefault()}
        onDrop={(event) => {
          event.preventDefault();
          importFiles(Array.from(event.dataTransfer?.files ?? []));
        }}
      >
        <div class="flex items-center justify-between">
          <h2 class="pl-0.5 text-[12px] font-medium text-muted-foreground">
            Theme
          </h2>
          <div class="flex items-center gap-1.5">
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="h-7 gap-1.5 px-2 text-[11px]"
              disabled={busy()}
              onClick={() => edit({ action: "create" })}
            >
              <Icon
                icon={PlusSignIcon}
                size={11}
                strokeWidth={2}
                class="size-3"
              />
              Create
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="h-7 px-2 text-[11px]"
              disabled={busy()}
              onClick={() => themeInput.click()}
            >
              Import a file
            </Button>
          </div>
          <input
            ref={themeInput}
            aria-label="Theme files"
            type="file"
            accept=".terax-theme,.json,application/json"
            multiple
            hidden
            onChange={(event) => {
              importFiles(Array.from(event.currentTarget.files ?? []));
              event.currentTarget.value = "";
            }}
          />
        </div>
        <SettingsError message={importError()} />
        <div class="grid grid-cols-2 gap-2">
          <For each={themes()}>
            {(entry) => {
              const colors = () => swatch(entry, mode());
              const selected = () => settings.prefs.themeId === entry.id;
              const isCustom = () => custom().includes(entry);
              return (
                <div
                  class={[
                    "group relative rounded-lg border transition-all",
                    selected()
                      ? "border-foreground/60 ring-1 ring-foreground/20"
                      : "border-border/60 hover:border-border",
                  ]}
                >
                  <button
                    type="button"
                    aria-pressed={selected() ? "true" : "false"}
                    title={entry.description}
                    disabled={busy()}
                    class={[
                      "flex h-full w-full items-center gap-3 rounded-lg p-2.5 text-left",
                      { "pr-16": isCustom() },
                    ]}
                    onPointerEnter={(event) => {
                      if (event.pointerType && event.pointerType !== "mouse")
                        return;
                      setPointer(entry.id);
                      preview(entry.id);
                    }}
                    onPointerLeave={() => {
                      setPointer(undefined);
                      preview(focus());
                    }}
                    onFocus={(event) => {
                      if (!event.currentTarget.matches(":focus-visible"))
                        return;
                      setFocus(entry.id);
                      preview(pointer() ?? entry.id);
                    }}
                    onBlur={() => {
                      setFocus(undefined);
                      preview(pointer());
                    }}
                    onKeyDown={(event) => {
                      if (event.key !== "Escape") return;
                      setPointer(undefined);
                      setFocus(undefined);
                      preview();
                    }}
                    onClick={() => {
                      void settings.update({ themeId: entry.id }).catch(() => {
                        if (pointer() === entry.id || focus() === entry.id)
                          preview();
                      });
                    }}
                  >
                    <span
                      class="flex h-10 w-14 shrink-0 items-center justify-center gap-1 rounded-md border border-border/40"
                      style={{
                        background: colors()?.background ?? "var(--background)",
                      }}
                    >
                      <span
                        class="h-5 w-2 rounded-sm"
                        style={{
                          background:
                            colors()?.primary ??
                            colors()?.accent ??
                            "var(--accent)",
                        }}
                      />
                      <span
                        class="h-5 w-2 rounded-sm opacity-70"
                        style={{
                          background:
                            colors()?.foreground ?? "var(--foreground)",
                        }}
                      />
                      <span
                        class="h-5 w-2 rounded-sm"
                        style={{
                          background: colors()?.muted ?? "var(--muted)",
                        }}
                      />
                    </span>
                    <span class="flex min-w-0 flex-1 flex-col">
                      <span class="truncate text-[12.5px] font-medium">
                        {entry.name}
                      </span>
                    </span>
                  </button>
                  <Show when={isCustom()}>
                    <div class="absolute inset-y-0 right-2 flex items-center gap-0.5 opacity-0 transition group-focus-within:opacity-100 group-hover:opacity-100">
                      <Button
                        type="button"
                        aria-label={`Edit ${entry.name}`}
                        title="Edit theme"
                        variant="ghost"
                        size="icon-xs"
                        class="text-muted-foreground hover:text-foreground"
                        disabled={busy()}
                        onClick={() => edit({ action: "edit", id: entry.id })}
                      >
                        <Icon icon={Edit02Icon} size={12} strokeWidth={1.75} />
                      </Button>
                      <Button
                        type="button"
                        aria-label={`Remove ${entry.name}`}
                        title="Remove theme"
                        variant="ghost"
                        size="icon-xs"
                        class="text-muted-foreground hover:text-destructive"
                        disabled={busy()}
                        onClick={() => remove(entry.id)}
                      >
                        ×
                      </Button>
                    </div>
                  </Show>
                </div>
              );
            }}
          </For>
        </div>
      </div>
    </div>
  );
}
