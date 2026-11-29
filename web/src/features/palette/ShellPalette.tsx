import {
  commands,
  type PaletteRows_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import {
  createEffect,
  createMemo,
  createSignal,
  createUniqueId,
  For,
  onCleanup,
  onSettled,
  Show,
} from "solid-js";
import { cancelPaletteQuery, queryPalette } from "./query";

type Action = { id: string; title: string; group: string; run(): void };
type Row = {
  title: string;
  detail?: string;
  select(): void;
};

export function ShellPalette(props: {
  initialMode: "commands" | "files" | "content";
  actions: readonly Action[];
  root: string | null;
  env: WorkspaceEnv;
  showHidden: boolean;
  onOpenFile: (path: string, line?: number, column?: number) => void;
  onDismiss: () => void;
}) {
  const listId = createUniqueId();
  const [query, setQuery] = createSignal<string>(() =>
    props.initialMode === "content" ? "#" : "",
  );
  const [reply, setReply] = createSignal<PaletteRows_Serialize>();
  const [selected, setSelected] = createSignal(0);
  const [message, setMessage] = createSignal("");
  let dialog!: HTMLDialogElement;
  let input!: HTMLInputElement;
  let list!: HTMLDivElement;

  function openFile(path: string, line?: number, column?: number) {
    if (props.root)
      void commands
        .paletteRecordRecentFile(props.root, path, props.env)
        .catch(() => {});
    props.onDismiss();
    props.onOpenFile(path, line, column);
  }

  const rows = createMemo<readonly Row[]>(() => {
    const result = reply();
    if (!result) return [];
    switch (result.mode) {
      case "commands": {
        const actions = new Map(
          props.actions.map((action) => [action.id, action]),
        );
        return result.rows.flatMap((id) => {
          const action = actions.get(id);
          if (!action) return [];
          return {
            title: action.title,
            detail: action.group,
            select() {
              void commands.paletteRecordUse(action.id).catch(() => {});
              props.onDismiss();
              action.run();
            },
          };
        });
      }
      case "files":
        return result.rows.map((file) => ({
          title: file.rel || file.name,
          select: () =>
            openFile(
              file.path,
              result.target.line ?? undefined,
              result.target.column ?? undefined,
            ),
        }));
      case "content":
        return result.rows.map((hit) => ({
          title: `${hit.rel}:${hit.line}`,
          detail: hit.text,
          select: () => openFile(hit.path, hit.line),
        }));
      case "help":
        return result.hints.map((hint) => ({
          title: hint.label,
          detail: hint.sigil,
          select() {
            setQuery(hint.sigil);
            input.focus();
          },
        }));
      default:
        return [];
    }
  });

  createEffect(
    () => ({
      query: query(),
      base:
        props.initialMode === "files"
          ? ("files" as const)
          : ("commands" as const),
      commands: props.actions,
      scope: {
        root: props.root,
        workspace: props.env,
        showHidden: props.showHidden,
      },
    }),
    ({ scope, ...query }) => {
      let active = true;
      setReply(undefined);
      setSelected(0);
      setMessage("Searching…");
      void queryPalette(query, scope).then(
        (result) => {
          if (!active || !result) return;
          setReply(result);
          setMessage(
            result.mode === "history"
              ? "Command history is unavailable"
              : result.mode === "themes"
                ? "Theme search is unavailable"
                : "No results",
          );
        },
        (error: unknown) => {
          if (active) setMessage(String(error));
        },
      );
      return () => {
        active = false;
      };
    },
  );

  onCleanup(() => {
    void cancelPaletteQuery().catch(() => {});
  });
  onSettled(() => {
    const previous = document.activeElement;
    dialog.showModal();
    input.focus();
    return () => {
      dialog.close();
      if (previous instanceof HTMLElement && previous.isConnected)
        previous.focus();
    };
  });

  const placeholder = () => {
    if (query().startsWith("#")) return "Find text in files...";
    if (props.initialMode === "files" || query().startsWith("/"))
      return "Go to file... (add :line to jump)";
    return "Type a command, / for files, # to find in files";
  };

  function keyDown(event: KeyboardEvent) {
    if (event.isComposing) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      props.onDismiss();
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      rows()[selected()]?.select();
      return;
    }
    const length = rows().length;
    if (length === 0 || (event.key !== "ArrowUp" && event.key !== "ArrowDown"))
      return;
    event.preventDefault();
    const index =
      (selected() + (event.key === "ArrowUp" ? -1 : 1) + length) % length;
    setSelected(index);
    list.children[index]?.scrollIntoView?.({ block: "nearest" });
  }

  return (
    <dialog
      ref={dialog}
      aria-label="Command Palette"
      data-shortcut-scope="command-palette"
      onCancel={(event) => {
        event.preventDefault();
        props.onDismiss();
      }}
      onPointerDown={(event) => {
        if (event.target === dialog) props.onDismiss();
      }}
      class="m-auto w-[min(680px,calc(100vw-32px))] rounded-xl border border-border/40 bg-popover text-popover-foreground shadow-lg backdrop:bg-black/50"
    >
      <div class="flex flex-col">
        <input
          ref={input}
          id="terax-command-palette-input"
          type="text"
          role="combobox"
          aria-label="Search commands and workspace"
          aria-autocomplete="list"
          aria-expanded="true"
          aria-controls={listId}
          aria-activedescendant={
            rows().length ? `${listId}-${selected()}` : undefined
          }
          value={query()}
          placeholder={placeholder()}
          onInput={(event) => setQuery(event.currentTarget.value)}
          onKeyDown={keyDown}
          class="h-11 border-b border-border/60 bg-transparent px-4 text-sm outline-none placeholder:text-muted-foreground"
        />
        <div
          ref={list}
          id={listId}
          role="listbox"
          aria-label="Results"
          class="max-h-[420px] overflow-y-auto p-1.5"
        >
          <For each={rows()}>
            {(row, index) => (
              <button
                type="button"
                tabindex={-1}
                id={`${listId}-${index()}`}
                role="option"
                aria-selected={selected() === index() ? "true" : "false"}
                onPointerMove={() => setSelected(index())}
                onClick={row.select}
                class={[
                  "flex w-full cursor-default items-center justify-between gap-2 rounded-lg text-left px-2.5 py-1.5 text-[12.5px]",
                  selected() === index() && "bg-accent text-accent-foreground",
                ]}
              >
                <span class="min-w-0 truncate">{row.title}</span>
                <Show when={row.detail}>
                  <span class="min-w-0 truncate text-[11px] text-muted-foreground">
                    {row.detail}
                  </span>
                </Show>
              </button>
            )}
          </For>
        </div>
        <Show when={!rows().length}>
          <p class="px-3 pb-3 text-xs text-muted-foreground" role="status">
            {message()}
          </p>
        </Show>
      </div>
    </dialog>
  );
}
