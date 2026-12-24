import type { EditorFormatter } from "@/core/commands";
import { shortcutLabel } from "@/features/shortcuts";
import { EXPOSED_LANGUAGES } from "@/features/tabs/languageCatalog";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Cancel01Icon } from "@hugeicons/core-free-icons";
import { For, Show } from "solid-js";
import { settingEntry, type SettingId } from "./catalog";
import { SectionHeader, SettingGroup, SettingRow, useSettings } from "./form";
import {
  PreferenceInput,
  PreferenceSelect,
  SelectRow,
  ToggleRow,
} from "./preferences/controls";
import { LspServersGroup } from "./preferences/LspServersGroup";

const FONT_SIZES = [10, 11, 12, 13, 14, 15, 16, 18, 20, 22, 24].map(
  (size) => [size, `${size} px`] as const,
);
const FORMATTERS: readonly (readonly [EditorFormatter, string])[] = [
  ["lsp", "Language server"],
  ["biome", "Biome"],
  ["prettier", "Prettier"],
  ["ruff", "Ruff"],
  ["rustfmt", "rustfmt"],
  ["gofmt", "gofmt"],
  ["clang-format", "clang-format"],
  ["shfmt", "shfmt"],
  ["zigfmt", "zig fmt"],
  ["custom", "Custom command"],
];

export function EditorSection() {
  const settings = useSettings();
  const prefs = () => settings.prefs;
  const usesCustom = () =>
    prefs().editorFormatter === "custom" ||
    Object.values(prefs().editorFormatterByLang).includes("custom");

  return (
    <div class="flex flex-col gap-6">
      <SectionHeader title="Files and editor" />
      <SettingGroup title="Editing">
        <SelectRow field="editorFontSize" choices={FONT_SIZES} />
        <ToggleRow field="vimMode" />
        <ToggleRow field="editorWordWrap" />
        <Show when={prefs().editorWordWrap}>
          <NumberRow
            setting="editorWordWrapColumn"
            value={prefs().editorWordWrapColumn}
            min={20}
            max={500}
            step={1}
            unit="columns"
            onCommit={(editorWordWrapColumn) =>
              settings.update({ editorWordWrapColumn })
            }
          />
        </Show>
      </SettingGroup>
      <SettingGroup title="Saving">
        <ToggleRow field="editorAutoSave" />
        <Show when={prefs().editorAutoSave}>
          <NumberRow
            setting="editorAutoSaveDelay"
            value={prefs().editorAutoSaveDelay}
            min={100}
            max={60000}
            step={100}
            unit="ms"
            onCommit={(editorAutoSaveDelay) =>
              settings.update({ editorAutoSaveDelay })
            }
          />
        </Show>
        <ToggleRow
          field="editorFormatOnSave"
          description={`When you save with ${shortcutLabel("editor.save", prefs().shortcuts) || "the shortcut"} or :w.`}
        />
        <Show when={prefs().editorFormatOnSave}>
          <SelectRow
            field="editorFormatter"
            choices={FORMATTERS}
            description={
              prefs().editorFormatter === "lsp"
                ? "The language server formats before the file is written."
                : "Runs on the saved file. Terax looks for it on your PATH."
            }
          />
          <Show when={usesCustom()}>
            <SettingRow setting="editorCustomFormatCommand">
              <PreferenceInput
                label="Formatter command"
                class="w-56 font-mono"
                value={prefs().editorCustomFormatCommand}
                placeholder="mytool --fix {file}"
                onCommit={(editorCustomFormatCommand) =>
                  settings.update({ editorCustomFormatCommand })
                }
              />
            </SettingRow>
          </Show>
          <FormatterOverrides />
        </Show>
      </SettingGroup>
      <SettingGroup title="File list">
        <ToggleRow field="showHidden" />
        <ToggleRow field="explorerGitDecorations" />
      </SettingGroup>
      <LspServersGroup />
    </div>
  );
}

function FormatterOverrides() {
  const settings = useSettings();
  const byLang = () => settings.prefs.editorFormatterByLang;
  const unused = () =>
    EXPOSED_LANGUAGES.filter((language) => !(language.ext in byLang()));
  const update = (editorFormatterByLang: Record<string, EditorFormatter>) =>
    settings.update({ editorFormatterByLang });

  return (
    <SettingRow
      setting="editorFormatterByLang"
      below={
        <For each={Object.keys(byLang())}>
          {(lang) => (
            <div class="flex items-center justify-end gap-2">
              <PreferenceSelect
                label={`Language for ${lang} override`}
                value={lang}
                choices={EXPOSED_LANGUAGES.filter(
                  ({ ext }) => ext === lang || !(ext in byLang()),
                ).map(({ ext, name }) => [ext, name])}
                onChange={(nextLang) => {
                  if (nextLang === lang) return;
                  const next = { ...byLang() };
                  next[nextLang] = next[lang];
                  delete next[lang];
                  return update(next);
                }}
              />
              <PreferenceSelect
                label={`Formatter for ${lang}`}
                value={byLang()[lang]}
                choices={FORMATTERS}
                onChange={(formatter) =>
                  update({ ...byLang(), [lang]: formatter })
                }
              />
              <Button
                variant="ghost"
                size="icon-xs"
                class="text-muted-foreground"
                aria-label={`Remove ${lang} override`}
                title="Remove"
                onClick={() => {
                  const next = { ...byLang() };
                  delete next[lang];
                  void update(next).catch(() => {});
                }}
              >
                <Icon icon={Cancel01Icon} size={12} strokeWidth={2} />
              </Button>
            </div>
          )}
        </For>
      }
    >
      <Button
        variant="outline"
        size="sm"
        disabled={unused().length === 0}
        onClick={() => {
          const first = unused()[0];
          if (first)
            void update({ ...byLang(), [first.ext]: "lsp" }).catch(() => {});
        }}
      >
        Add language
      </Button>
    </SettingRow>
  );
}

function NumberRow(props: {
  setting: SettingId;
  value: number;
  min: number;
  max: number;
  step: number;
  unit: string;
  onCommit: (value: number) => Promise<void>;
}) {
  return (
    <SettingRow setting={props.setting}>
      <div class="flex items-center gap-2">
        <PreferenceInput
          label={settingEntry(props.setting).label}
          type="number"
          class="w-20 text-right tabular-nums [appearance:textfield] [&::-webkit-outer-spin-button]:appearance-none [&::-webkit-inner-spin-button]:appearance-none"
          value={String(props.value)}
          min={props.min}
          max={props.max}
          step={props.step}
          normalize={(value) => {
            const number = Number(value);
            return Number.isFinite(number)
              ? String(
                  Math.min(props.max, Math.max(props.min, Math.round(number))),
                )
              : String(props.value);
          }}
          onCommit={(value) => props.onCommit(Number(value))}
        />
        <span class="text-[12px] text-muted-foreground">{props.unit}</span>
      </div>
    </SettingRow>
  );
}
