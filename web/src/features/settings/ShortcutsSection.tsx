import type { KeyBinding, ShortcutId } from "@/core/commands";
import { shortcutLabel } from "@/features/shortcuts/shortcuts";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Input } from "@/ui/input";
import { Kbd, KbdGroup } from "@/ui/kbd";
import {
  ArrowTurnBackwardIcon,
  Delete02Icon,
  Search01Icon,
} from "@hugeicons/core-free-icons";
import {
  SHORTCUT_GROUPS,
  SHORTCUTS,
} from "@shared/modules/shortcuts/shortcuts";
import { createMemo, createSignal, For, Show } from "solid-js";
import { SectionHeader, useSettings } from "./form";

const capture = (event: KeyboardEvent): KeyBinding | undefined => {
  if (
    event.repeat ||
    event.isComposing ||
    [
      "Control",
      "Shift",
      "Alt",
      "AltGraph",
      "Meta",
      "Dead",
      "Unidentified",
    ].includes(event.key)
  )
    return;
  const {
    key,
    ctrlKey: ctrl,
    altKey: alt,
    metaKey: meta,
    shiftKey: shift,
  } = event;
  if (!ctrl && !alt && !meta && (!shift || key.length === 1)) return;
  return { key, ctrl, alt, meta, shift };
};

export function ShortcutsSection() {
  const settings = useSettings();
  const [search, setSearch] = createSignal("");
  const [recording, setRecording] = createSignal<ShortcutId>();
  const [saving, setSaving] = createSignal(false);
  let resetDialog!: HTMLDialogElement;
  const filtered = createMemo(() => {
    const query = search().trim().toLowerCase();
    return SHORTCUTS.filter(
      (item) =>
        item.id !== "tab.selectByIndex" &&
        (item.label.toLowerCase().includes(query) ||
          item.group.toLowerCase().includes(query)),
    );
  });

  const save = async (shortcuts: typeof settings.prefs.shortcuts) => {
    if (saving()) return;
    setSaving(true);
    try {
      await settings.update({ shortcuts });
    } catch {
      // The shared settings form displays Rust validation errors.
    } finally {
      setSaving(false);
    }
  };

  const record = (id: ShortcutId, event: KeyboardEvent) => {
    if (recording() !== id) return;
    if (
      event.key === "Tab" &&
      !event.ctrlKey &&
      !event.altKey &&
      !event.metaKey
    )
      return;
    event.preventDefault();
    event.stopPropagation();
    if (event.key === "Escape") {
      setRecording(undefined);
      return;
    }
    const binding = capture(event);
    if (binding) {
      setRecording(undefined);
      void save({ ...settings.prefs.shortcuts, [id]: [binding] });
    }
  };

  return (
    <div class="flex flex-col gap-6">
      <div class="flex items-center justify-between">
        <SectionHeader
          title="Shortcuts"
          description="View and customize keyboard shortcuts."
        />
        <Button
          type="button"
          variant="outline"
          size="sm"
          class="h-8 gap-1.5 px-2.5 text-[11px]"
          disabled={saving()}
          onClick={() => resetDialog.showModal()}
        >
          <Icon
            icon={ArrowTurnBackwardIcon}
            size={12}
            class="size-3"
            strokeWidth={2}
          />
          Reset All
        </Button>
      </div>
      <div class="relative">
        <Icon
          icon={Search01Icon}
          size={14}
          strokeWidth={2}
          class="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-muted-foreground"
        />
        <Input
          type="search"
          aria-label="Search shortcuts"
          placeholder="Search shortcuts..."
          value={search()}
          onInput={(event) => setSearch(event.currentTarget.value)}
          class="h-9 pl-9 text-[12.5px]"
        />
      </div>
      <div class="flex flex-col gap-8">
        <For each={SHORTCUT_GROUPS}>
          {(group) => {
            const items = createMemo(() =>
              filtered().filter((item) => item.group === group),
            );
            return (
              <Show when={items().length}>
                <div class="flex flex-col gap-3">
                  <h3 class="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
                    {group}
                  </h3>
                  <div class="flex flex-col divide-y divide-border/40 overflow-hidden rounded-lg border border-border/60 bg-card/40">
                    <For each={items()}>
                      {(item) => {
                        const isRecording = () => recording() === item.id;
                        const binding = createMemo(() =>
                          shortcutLabel(item.id, settings.prefs.shortcuts),
                        );
                        const modified = () =>
                          settings.prefs.shortcuts[item.id] !== undefined;
                        return (
                          <div class="group flex items-center justify-between px-3 py-2.5 transition-colors hover:bg-muted/30">
                            <span class="text-[12.5px] font-medium">
                              {item.label}
                            </span>
                            <div class="flex items-center gap-2">
                              <button
                                type="button"
                                disabled={saving()}
                                aria-label={
                                  isRecording()
                                    ? `Recording shortcut for ${item.label}. Press Escape to cancel.`
                                    : `Change shortcut for ${item.label} (${binding() || "Unassigned"})`
                                }
                                onClick={(event) => {
                                  event.currentTarget.focus();
                                  setRecording(
                                    isRecording() ? undefined : item.id,
                                  );
                                }}
                                onBlur={() => {
                                  if (isRecording()) setRecording(undefined);
                                }}
                                onKeyDown={(event) => record(item.id, event)}
                                class="flex min-w-[100px] cursor-pointer items-center justify-end gap-1 rounded-sm focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
                              >
                                <Show
                                  when={isRecording()}
                                  fallback={
                                    <Show
                                      when={binding()}
                                      fallback={
                                        <span class="text-[11px] text-muted-foreground italic">
                                          Unassigned
                                        </span>
                                      }
                                    >
                                      <KbdGroup>
                                        <For each={binding().split(" ")}>
                                          {(token) => (
                                            <Kbd class="transition-colors group-hover:bg-accent group-hover:text-accent-foreground">
                                              {token}
                                            </Kbd>
                                          )}
                                        </For>
                                      </KbdGroup>
                                    </Show>
                                  }
                                >
                                  <span class="flex items-center gap-2 rounded bg-accent/50 px-2 py-1 text-[11px] ring-1 ring-accent">
                                    <span class="font-medium motion-safe:animate-pulse">
                                      Recording...
                                    </span>
                                    <span class="text-muted-foreground">
                                      (Esc to cancel)
                                    </span>
                                  </span>
                                </Show>
                              </button>
                              <Show when={!isRecording()}>
                                <div class="flex items-center gap-1">
                                  <Show when={modified()}>
                                    <Button
                                      type="button"
                                      variant="ghost"
                                      size="icon"
                                      class="size-7 text-muted-foreground hover:text-foreground"
                                      disabled={saving()}
                                      onClick={() => {
                                        const next = {
                                          ...settings.prefs.shortcuts,
                                        };
                                        delete next[item.id];
                                        void save(next);
                                      }}
                                      aria-label={`Reset shortcut for ${item.label}`}
                                      title="Reset to default"
                                    >
                                      <Icon
                                        icon={ArrowTurnBackwardIcon}
                                        size={12}
                                        class="size-3"
                                      />
                                    </Button>
                                  </Show>
                                  <Button
                                    type="button"
                                    variant="ghost"
                                    size="icon"
                                    class="size-7 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100 hover:text-destructive"
                                    disabled={saving()}
                                    onClick={() =>
                                      void save({
                                        ...settings.prefs.shortcuts,
                                        [item.id]: [],
                                      })
                                    }
                                    aria-label={`Clear shortcut for ${item.label}`}
                                    title="Clear shortcut"
                                  >
                                    <Icon
                                      icon={Delete02Icon}
                                      size={12}
                                      class="size-3"
                                    />
                                  </Button>
                                </div>
                              </Show>
                            </div>
                          </div>
                        );
                      }}
                    </For>
                  </div>
                </div>
              </Show>
            );
          }}
        </For>
      </div>
      <dialog
        ref={resetDialog}
        aria-labelledby="reset-shortcuts-heading"
        aria-describedby="reset-shortcuts-description"
        class="fixed inset-0 m-auto w-[min(26rem,calc(100%-2rem))] rounded-xl border border-border bg-popover p-5 text-popover-foreground shadow-lg backdrop:bg-black/50"
      >
        <h3 id="reset-shortcuts-heading" class="text-sm font-semibold">
          Reset all shortcuts?
        </h3>
        <p
          id="reset-shortcuts-description"
          class="mt-2 text-xs text-muted-foreground"
        >
          This will revert all your custom keyboard shortcuts to their factory
          defaults. This action cannot be undone.
        </p>
        <div class="mt-4 flex justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => resetDialog.close()}
          >
            Cancel
          </Button>
          <Button
            type="button"
            variant="destructive"
            size="sm"
            onClick={() => {
              resetDialog.close();
              void save({});
            }}
          >
            Reset All
          </Button>
        </div>
      </dialog>
    </div>
  );
}
