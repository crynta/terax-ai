import type { KeyBinding, ShortcutId, Tab } from "@/core/commands";
import { resolveShortcut } from "@/features/shortcuts/lib/resolveShortcut";
import {
  inFindBar,
  isPaneFind,
  shouldDisableAskSelection,
  shouldDisablePaneSwapShortcut,
} from "@/features/shortcuts/lib/shortcutScope";
import {
  getBindingTokens,
  SHORTCUTS,
} from "@/features/shortcuts/shortcutCatalog";
import { isTerminalSurfaceTarget } from "@/core/terminalSurfaceTarget";
import { createMemo, onSettled } from "solid-js";

export type { ShortcutId } from "@/core/commands";
export {
  buildShortcuts,
  SHORTCUTS,
  tabDigit,
} from "@/features/shortcuts/shortcutCatalog";

export type ShortcutHandlers = Partial<
  Record<ShortcutId, (event: KeyboardEvent) => void>
>;
type Overrides = Partial<Record<ShortcutId, KeyBinding[]>>;

// Specta accepts null for omitted modifiers. The shared resolver coerces these
// with Boolean. The shortcut catalog uses booleans and undefined.
function normalizeOverrides(user: Overrides) {
  const shortcuts: Parameters<typeof resolveShortcut>[1]["user"] = {};
  for (const { id } of SHORTCUTS) {
    const bindings = user[id];
    if (bindings) {
      shortcuts[id] = bindings.map(({ key, ctrl, alt, shift, meta }) => ({
        key,
        ctrl: ctrl ?? undefined,
        alt: alt ?? undefined,
        shift: shift ?? undefined,
        meta: meta ?? undefined,
      }));
    }
  }
  return shortcuts;
}

export function shortcutLabel(id: ShortcutId, user: Overrides = {}) {
  const override = user[id]?.[0];
  const binding = override
    ? {
        key: override.key,
        ctrl: !!override.ctrl,
        shift: !!override.shift,
        alt: !!override.alt,
        meta: !!override.meta,
      }
    : user[id] === undefined
      ? SHORTCUTS.find((item) => item.id === id)?.defaultBindings[0]
      : undefined;
  return getBindingTokens(binding).join(" ");
}

let held = false;
/** The welcome shows what the keys are, so the window must not act on them. */
export function holdShortcuts() {
  held = true;
  return () => {
    held = false;
  };
}

export function installShortcuts(options: {
  user?: () => Overrides | undefined;
  /** Works while the others are held. */
  always?: boolean;
  handlers: () => ShortcutHandlers;
  isDisabled?: (id: ShortcutId, e: KeyboardEvent) => boolean;
  allowCtrlF?: () => boolean;
  shortcuts?: typeof SHORTCUTS;
}) {
  const user = createMemo(() => normalizeOverrides(options.user?.() ?? {}));
  onSettled(() => {
    const dispatch = (event: KeyboardEvent) => {
      if (held && !options.always) return;
      const handlers = options.handlers();
      let id = resolveShortcut(event, {
        shortcuts: options.shortcuts ?? SHORTCUTS,
        user: user(),
        isDisabled: options.isDisabled,
        hasHandler: (id) => handlers[id] !== undefined,
      });
      if (
        !id &&
        isPaneFind(event, options.allowCtrlF) &&
        handlers["search.focus"] &&
        !user()["search.focus"] &&
        !options.isDisabled?.("search.focus", event)
      )
        id = "search.focus";
      if (id === null) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      handlers[id]?.(event);
    };
    window.addEventListener("keydown", dispatch, true);
    return () => window.removeEventListener("keydown", dispatch, true);
  });
}

export function shellShortcutDisabled(
  id: ShortcutId,
  event: KeyboardEvent,
  context: {
    activeTab: Tab | null | undefined;
    cards?: boolean;
    hasSelection?: () => boolean;
  },
): boolean {
  const { activeTab } = context;
  if (id === "search.focus")
    return (
      event.isComposing ||
      event.keyCode === 229 ||
      (event.target instanceof Element &&
        !!event.target.closest('[aria-modal="true"]'))
    );
  if (
    shouldDisablePaneSwapShortcut(
      id,
      context.cards
        ? 2
        : activeTab?.kind === "terminal"
          ? activeTab.tree.kind === "split"
            ? 2
            : 1
          : null,
    )
  )
    return true;
  if (id.startsWith("editor."))
    return (
      activeTab?.kind !== "editor" || (id !== "editor.save" && inFindBar(event))
    );
  const inTerminal = () =>
    isTerminalSurfaceTarget(event.target ?? document.activeElement);
  if (id === "ai.askSelection") {
    return shouldDisableAskSelection(
      event,
      inTerminal,
      context.hasSelection ??
        (() => !!window.getSelection()?.toString().trim()),
    );
  }
  if (id === "terminal.clear") return !inTerminal();
  if (
    id === "terminal.toggleInput" ||
    id === "blocks.prev" ||
    id === "blocks.next"
  ) {
    return activeTab?.kind !== "terminal" || !activeTab.blocks;
  }
  return id === "sidebar.toggle" && !event.shiftKey && inTerminal();
}
