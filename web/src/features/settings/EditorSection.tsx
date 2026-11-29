import type { EditorFormatter } from "@/core/commands";
import { shortcutLabel } from "@/features/shortcuts/shortcuts";
import { EXPOSED_LANGUAGES } from "@/features/tabs/languageCatalog";
import { Icon } from "@/ui/Icon";
import { Cancel01Icon } from "@hugeicons/core-free-icons";
import { For, Show } from "solid-js";
import { SectionHeader, SettingGroup, SettingRow, useSettings } from "./form";
import {
  PreferenceInput,
  PreferenceSelect,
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
      <SectionHeader
        title="Editor"
        description="Editing behavior, saving, and language servers."
      />
      <SettingGroup title="Appearance">
        <SettingRow label="Font size" description="Code editor text size.">
          <PreferenceSelect
            label="Font size"
            value={prefs().editorFontSize}
            choices={FONT_SIZES}
            onChange={(editorFontSize) =>
              void settings.run(() => settings.update({ editorFontSize }))
            }
          />
        </SettingRow>
      </SettingGroup>
      <SettingGroup title="Editing">
        <ToggleRow
          label="Vim mode"
          description="Enable Vim keybindings in the code editor."
          field="vimMode"
        />
        <ToggleRow
          label="Word wrap"
          description="Wrap long lines instead of scrolling horizontally."
          field="editorWordWrap"
        />
        <Show when={prefs().editorWordWrap}>
          <NumberRow
            label="Wrap column"
            description="Soft-wrap at this column, or earlier when the editor is narrower."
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
        <ToggleRow
          label="Auto save"
          description="Automatically save files after a delay when changes are detected."
          field="editorAutoSave"
        />
        <Show when={prefs().editorAutoSave}>
          <NumberRow
            label="Auto save delay"
            description="Delay before unsaved changes are saved automatically."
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
          label="Format on save"
          description={`Format the file on explicit save (${shortcutLabel("editor.save", prefs().shortcuts)} / :w) with the formatter below.`}
          field="editorFormatOnSave"
        />
        <Show when={prefs().editorFormatOnSave}>
          <SettingRow
            label="Formatter"
            description="Language server formats the buffer before writing; external tools run on the saved file from your PATH."
          >
            <PreferenceSelect
              label="Formatter"
              value={prefs().editorFormatter}
              choices={FORMATTERS}
              class="h-9 w-40"
              onChange={(editorFormatter) =>
                void settings.run(() => settings.update({ editorFormatter }))
              }
            />
          </SettingRow>
          <Show when={usesCustom()}>
            <SettingRow
              label="Custom command"
              description="Runs on the saved file; {file} is replaced with the quoted path (appended when omitted)."
            >
              <PreferenceInput
                label="Custom command"
                class="w-64 font-mono"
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
    void settings.run(() => settings.update({ editorFormatterByLang }));

  return (
    <>
      <SettingRow
        label="Language overrides"
        description="Use a different formatter for specific languages (e.g. Ruff for Python)."
      >
        <button
          type="button"
          disabled={unused().length === 0}
          class="h-8 rounded-md border border-border px-3 text-[12px] text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-50"
          onClick={() => {
            const first = unused()[0];
            if (first) update({ ...byLang(), [first.ext]: "lsp" });
          }}
        >
          Add override
        </button>
      </SettingRow>
      <For each={Object.keys(byLang())}>
        {(lang) => (
          <div class="flex items-center justify-end gap-2 rounded-md border border-border/50 bg-muted/20 px-3 py-1.5">
            <PreferenceSelect
              label={`Language for ${lang} override`}
              value={lang}
              class="h-9 w-44"
              choices={EXPOSED_LANGUAGES.filter(
                ({ ext }) => ext === lang || !(ext in byLang()),
              ).map(({ ext, name }) => [ext, name])}
              onChange={(nextLang) => {
                if (nextLang === lang) return;
                const next = { ...byLang() };
                next[nextLang] = next[lang];
                delete next[lang];
                update(next);
              }}
            />
            <PreferenceSelect
              label={`Formatter for ${lang}`}
              value={byLang()[lang]}
              class="h-9 w-40"
              choices={FORMATTERS}
              onChange={(formatter) =>
                update({ ...byLang(), [lang]: formatter })
              }
            />
            <button
              type="button"
              class="rounded p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
              aria-label={`Remove ${lang} override`}
              title="Remove override"
              onClick={() => {
                const next = { ...byLang() };
                delete next[lang];
                update(next);
              }}
            >
              <Icon icon={Cancel01Icon} size={12} strokeWidth={2} />
            </button>
          </div>
        )}
      </For>
    </>
  );
}

function NumberRow(props: {
  label: string;
  description: string;
  value: number;
  min: number;
  max: number;
  step: number;
  unit: string;
  onCommit: (value: number) => Promise<void>;
}) {
  return (
    <SettingRow label={props.label} description={props.description}>
      <div class="flex items-center gap-2">
        <PreferenceInput
          label={props.label}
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
        <span class="text-[11px] text-muted-foreground">{props.unit}</span>
      </div>
    </SettingRow>
  );
}
