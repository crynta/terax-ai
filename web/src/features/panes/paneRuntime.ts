import type { Tab } from "@/core/commands";
import type { SearchTarget } from "@/features/header/SearchInline";
import { createMemo, createSignal } from "solid-js";

type MaybePromise = void | Promise<void>;
type PaneSearch<K extends SearchTarget["kind"]> = SearchTarget & { kind: K };

export type PaneCapabilities = {
  terminal: {
    search?: PaneSearch<"terminal">;
    clear?(): void;
    toggleInput?(): void;
    navigateBlocks?(direction: -1 | 1): void;
    cd?(path: string): MaybePromise;
    selection?(): string | null;
  };
  editor: {
    search?: PaneSearch<"editor">;
    openSearch?(): void;
    undo?(): void;
    redo?(): void;
    save?(): MaybePromise;
    saveAs?(): MaybePromise;
    jumpTo?(line: number, column?: number): void;
    diagnostics?(): { errors: number; warnings: number };
    aiComplete?(): void;
    codeComplete?(): void;
  };
  "git-history": { search?: PaneSearch<"git-history"> };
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

export function createPaneRuntime(active: () => Tab | undefined) {
  const [registrations, setRegistrations] = createSignal<Registration[]>([]);
  function register(registration: Registration) {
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

  return {
    register,
    terminal: () => {
      const item = current();
      return item?.kind === "terminal" ? item.capabilities : undefined;
    },
    editor: () => {
      const item = current();
      return item?.kind === "editor" ? item.capabilities : undefined;
    },
    search: () => current()?.capabilities.search,
  };
}
