import { commands, type Tab } from "@/core/commands";
import { sameEditorPath } from "@/core/desktopPaths";
import type { SearchTarget } from "@/core/searchTarget";
import {
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  untrack,
} from "solid-js";

type MaybePromise = void | Promise<void>;
type PaneSearch<K extends SearchTarget["kind"]> = SearchTarget & { kind: K };

export type DiffSearch = { search: PaneSearch<"editor"> };

export type PaneCapabilities = {
  terminal: {
    readonly ptyId?: number;
    search?: PaneSearch<"terminal">;
    insertCommand?(text: string): boolean | Promise<boolean>;
    /** Pastes into the program that runs here. Never where a line would run. */
    pasteText?(text: string): boolean;
    /** Types here without running it, wherever the keyboard is. */
    typeText?(text: string): boolean;
    clear?(): void;
    toggleInput?(): void;
    navigateBlocks?(direction: -1 | 1): void;
    cd?(path: string): MaybePromise;
    /** The newest output is on screen. */
    atEnd?(): boolean;
    /** Shows the newest output and takes the keyboard. */
    toEnd?(): void;
    selection?(): string | null;
  };
  editor: {
    search?: PaneSearch<"editor">;
    selection?(): string | null;
    undo?(): void;
    redo?(): void;
    save?(): MaybePromise;
    saveAs?(): MaybePromise;
    jumpTo?(line: number, column?: number, focus?: boolean): void;
    diagnostics?(): { errors: number; warnings: number };
    aiComplete?(): void;
    codeComplete?(): void;
  };
  "git-history": { search?: PaneSearch<"git-history"> };
  "ai-diff": DiffSearch;
  "git-diff": DiffSearch;
  "git-commit-file": DiffSearch;
};

type RuntimeKind = keyof PaneCapabilities;
type Scope = { tabId: number; leafId?: number };
type Registration = {
  [K in RuntimeKind]: {
    kind: K;
    scope: () => Scope | undefined;
    capabilities: PaneCapabilities[K];
  };
}[RuntimeKind];

export type PaneRuntime = ReturnType<typeof createPaneRuntime>;

export type BeginEditorNavigation = (spaceId: string) => {
  isCurrent(): boolean;
  open(path: string, line: number, column?: number): Promise<void>;
};

type EditorNavigation = {
  spaceId: string;
  source: number;
  path?: string;
  line?: number;
  column?: number;
  observedTarget?: number;
};

export function createPaneRuntime(
  active: () => Tab | undefined,
  activeSpaceId: () => string | undefined,
) {
  const [registrations, setRegistrations] = createSignal<Registration[]>([]);
  const pendingJumps = new Map<number, { line: number; focus: boolean }>();

  function deliverJump(registration: Registration) {
    if (registration.kind !== "editor" || !registration.capabilities.jumpTo)
      return;
    const tabId = untrack(() => registration.scope()?.tabId);
    if (tabId === undefined) return;
    const request = pendingJumps.get(tabId);
    if (!request) return;
    pendingJumps.delete(tabId);
    registration.capabilities.jumpTo(request.line, undefined, request.focus);
  }

  function navigateEditor(tabId: number, line: number, focus: boolean) {
    pendingJumps.set(tabId, { line, focus });
    for (const registration of untrack(registrations))
      deliverJump(registration);
  }

  function register(registration: Registration) {
    deliverJump(registration);
    setRegistrations((list) => [...list, registration]);
    return () =>
      setRegistrations((list) => list.filter((item) => item !== registration));
  }

  const current = createMemo(() => {
    const tab = active();
    if (!tab) return;
    const leaf = tab.kind === "terminal" ? tab.activeLeafId : undefined;
    const list = registrations();
    for (let index = list.length - 1; index >= 0; index--) {
      const item = list[index];
      if (item.kind !== tab.kind) continue;
      const scope = item.scope();
      if (scope?.tabId === tab.id && scope.leafId === leaf) return item;
    }
  });

  let latest: EditorNavigation | undefined;
  const [arrival, setArrival] = createSignal<{
    request: EditorNavigation;
    tabId: number;
  }>();
  onCleanup(() => {
    latest = undefined;
    pendingJumps.clear();
  });

  createEffect(
    () => {
      const tab = active();
      return {
        spaceId: activeSpaceId(),
        tabId: tab?.id,
        path: tab?.kind === "editor" ? tab.path : undefined,
        capability: activeEditor()?.jumpTo,
        arrival: arrival(),
      };
    },
    ({ spaceId, tabId, path, capability, arrival }) => {
      const request = latest;
      if (!request) return;
      if (request.spaceId !== spaceId || tabId === undefined) {
        latest = undefined;
        return;
      }
      if (tabId === request.source && request.observedTarget === undefined)
        return;
      const committed =
        arrival?.request === request ? arrival.tabId : undefined;
      if (
        request.path === undefined ||
        !sameEditorPath(path, request.path) ||
        (request.observedTarget !== undefined &&
          tabId !== request.observedTarget) ||
        (committed !== undefined && tabId !== committed)
      ) {
        latest = undefined;
        return;
      }
      request.observedTarget = tabId;
      if (committed === tabId && capability && request.line !== undefined) {
        latest = undefined;
        capability(request.line, request.column);
      }
    },
  );

  const beginEditorNavigation: BeginEditorNavigation = (spaceId) => {
    const source = untrack(() => active()?.id);
    const request: EditorNavigation | undefined =
      source === undefined || untrack(activeSpaceId) !== spaceId
        ? undefined
        : { spaceId, source };
    latest = request;
    setArrival(undefined);
    const isCurrent = () =>
      request !== undefined &&
      latest === request &&
      untrack(activeSpaceId) === spaceId &&
      untrack(() => active()?.id) === source;
    return {
      isCurrent,
      async open(path, line, column) {
        if (!request || !isCurrent()) return;
        request.path = path;
        request.line = line;
        request.column = column;
        try {
          const tabId = await commands.workspaceCommand({
            kind: "openTab",
            spaceId,
            tab: { kind: "editor", path, pin: true },
            activate: true,
          });
          if (request !== latest) return;
          if (tabId === null) {
            latest = undefined;
            return;
          }
          setArrival({ request, tabId });
        } catch (error) {
          if (request !== latest) return;
          latest = undefined;
          throw error;
        }
      },
    };
  };

  function activeEditor() {
    const item = current();
    return item?.kind === "editor" ? item.capabilities : undefined;
  }

  return {
    register,
    beginEditorNavigation,
    navigateEditor,
    terminal: () => {
      const item = current();
      return item?.kind === "terminal" ? item.capabilities : undefined;
    },
    editor: activeEditor,
    search: () => current()?.capabilities.search,
  };
}
