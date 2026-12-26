import type { KeyBinding, ShortcutId } from "@/core/commands";
import {
  getBindingTokens,
  SHORTCUT_GROUPS,
  SHORTCUTS,
} from "@/features/shortcuts";
import { Button } from "@/ui/button";
import { AlertDialog } from "@/ui/dialog";
import { Icon } from "@/ui/Icon";
import { Input } from "@/ui/input";
import { Kbd, KbdGroup } from "@/ui/kbd";
import {
  ArrowTurnBackwardIcon,
  Delete02Icon,
  Search01Icon,
} from "@hugeicons/core-free-icons";
import { createMemo, createSignal, For, Show } from "solid-js";
import { SectionHeader, SettingsError, useSettings } from "./form";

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
  const [refused, setRefused] = createSignal<{
    id?: ShortcutId;
    message: string;
  }>();
  const [resetOpen, setResetOpen] = createSignal(false);
  let resetTrigger!: HTMLButtonElement;
  const filtered = createMemo(() => {
    const query = search().trim().toLowerCase();
    return SHORTCUTS.filter(
      (item) =>
        item.id !== "tab.selectByIndex" &&
        (item.label.toLowerCase().includes(query) ||
          item.group.toLowerCase().includes(query)),
    );
  });

  const save = async (
    shortcuts: typeof settings.prefs.shortcuts,
    id?: ShortcutId,
  ) => {
    if (saving()) return;
    setSaving(true);
    setRefused(undefined);
    try {
      await settings.update({ shortcuts }, undefined, (message) => {
        const other = message.match(/conflicts with ([\w.]+)/)?.[1];
        const label = SHORTCUTS.find((item) => item.id === other)?.label;
        setRefused({
          id,
          message: label ? `"${label}" already uses these keys.` : message,
        });
      });
    } catch {
      // Shown beside the shortcut.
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
      void save({ ...settings.prefs.shortcuts, [id]: [binding] }, id);
    }
  };

  return (
    <div class="flex flex-col gap-6">
      <div class="flex items-center justify-between">
        <SectionHeader title="Shortcuts" />
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={saving()}
          ref={resetTrigger}
          onClick={() => setResetOpen(true)}
        >
          <Icon
            icon={ArrowTurnBackwardIcon}
            size={12}
            class="size-3"
            strokeWidth={2}
          />
          Reset all
        </Button>
      </div>
      <div data-setting="shortcuts" class="relative rounded-3xl">
        <Icon
          icon={Search01Icon}
          size={14}
          strokeWidth={2}
          class="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-muted-foreground"
        />
        <Input
          type="search"
          aria-label="Search shortcuts"
          placeholder="Find a shortcut"
          value={search()}
          onInput={(event) => setSearch(event.currentTarget.value)}
          class="h-9 pl-9 text-[12.5px]"
        />
      </div>
      <div class="flex flex-col gap-6">
        <For each={SHORTCUT_GROUPS}>
          {(group) => {
            const items = createMemo(() =>
              filtered().filter((item) => item.group === group),
            );
            return (
              <Show when={items().length}>
                <div class="flex flex-col gap-2">
                  <h2 class="pl-0.5 text-[12px] font-medium text-muted-foreground">
                    {group}
                  </h2>
                  <div class="flex flex-col divide-y divide-border/50 overflow-hidden rounded-lg border border-border/60 bg-card/60">
                    <For each={items()}>
                      {(item) => {
                        const isRecording = () => recording() === item.id;
                        const bindings = createMemo(() =>
                          (
                            settings.prefs.shortcuts[item.id] ??
                            item.defaultBindings
                          ).map(getBindingTokens),
                        );
                        const modified = () =>
                          settings.prefs.shortcuts[item.id] !== undefined;
                        return (
                          <div data-setting={`shortcut:${item.id}`}>
                            <div class="group flex min-h-11 flex-wrap items-center justify-between gap-2 px-3.5 py-1.5 transition-colors hover:bg-muted/30">
                              <span class="text-[13px] font-medium">
                                {item.label}
                              </span>
                              <div class="flex flex-row-reverse items-center gap-2">
                                <button
                                  type="button"
                                  disabled={saving()}
                                  aria-label={
                                    isRecording()
                                      ? `Recording shortcut for ${item.label}. Press Escape to cancel.`
                                      : `Change shortcut for ${item.label} (${
                                          bindings()
                                            .map((tokens) => tokens.join(" "))
                                            .join(" or ") || "Unassigned"
                                        })`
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
                                  class="flex min-w-[100px] cursor-pointer flex-wrap items-center justify-end gap-1 rounded-sm outline-offset-2"
                                >
                                  <Show
                                    when={isRecording()}
                                    fallback={
                                      <Show
                                        when={bindings().length}
                                        fallback={
                                          <span class="text-[11.5px] text-muted-foreground">
                                            None
                                          </span>
                                        }
                                      >
                                        <For each={bindings()}>
                                          {(tokens, index) => (
                                            <span class="inline-flex items-center gap-1">
                                              <Show when={index() > 0}>
                                                <span class="text-[10px] text-muted-foreground">
                                                  or
                                                </span>
                                              </Show>
                                              <KbdGroup>
                                                <For each={tokens}>
                                                  {(token) => (
                                                    <Kbd class="transition-colors group-hover:bg-accent group-hover:text-accent-foreground">
                                                      {token}
                                                    </Kbd>
                                                  )}
                                                </For>
                                              </KbdGroup>
                                            </span>
                                          )}
                                        </For>
                                      </Show>
                                    }
                                  >
                                    <span class="flex items-center gap-2 rounded bg-accent/50 px-2 py-1 text-[11px] ring-1 ring-accent">
                                      <span class="font-medium motion-safe:animate-pulse">
                                        Press the keys
                                      </span>
                                      <span class="text-muted-foreground">
                                        Esc cancels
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
                                          void save(next, item.id);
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
                                        void save(
                                          {
                                            ...settings.prefs.shortcuts,
                                            [item.id]: [],
                                          },
                                          item.id,
                                        )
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
                            <Show when={refused()?.id === item.id}>
                              <div class="px-3.5 pb-2.5">
                                <SettingsError
                                  message={refused()?.message ?? ""}
                                />
                              </div>
                            </Show>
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
      <Show when={refused() && !refused()?.id}>
        <SettingsError message={refused()?.message ?? ""} />
      </Show>
      <Show when={resetOpen()}>
        <AlertDialog
          title="Reset all shortcuts?"
          returnFocus={resetTrigger}
          description="Every shortcut you changed goes back to what Terax came with. This cannot be undone."
          onDismiss={() => setResetOpen(false)}
        >
          <div class="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
            <Button
              type="button"
              variant="outline"
              data-dialog-initial-focus
              onClick={() => setResetOpen(false)}
            >
              Cancel
            </Button>
            <Button
              type="button"
              variant="destructive"
              onClick={() => {
                setResetOpen(false);
                void save({});
              }}
            >
              Reset all
            </Button>
          </div>
        </AlertDialog>
      </Show>
    </div>
  );
}
