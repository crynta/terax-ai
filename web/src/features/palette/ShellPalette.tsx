import {
  commands,
  type PaletteBase,
  type PalettePage,
  type PaletteRows_Serialize,
  type PaletteTheme,
  type WorkspaceEnv,
} from "@/core/commands";
import { Dialog } from "@/ui/dialog";
import { errorText } from "@/core/errorText";
import { FileIcon } from "@/ui/FileIcon";
import { Icon } from "@/ui/Icon";
import "@/ui/scroll-area.css";
import {
  AlertCircleIcon,
  ArrowTurnBackwardIcon,
  CommandIcon,
  SearchIcon,
  TerminalIcon,
  Tick02Icon,
} from "@hugeicons/core-free-icons";
import type { ComponentProps, JSX } from "@solidjs/web";
import {
  createEffect,
  createMemo,
  createSignal,
  createUniqueId,
  For,
  onCleanup,
  Show,
  untrack,
} from "solid-js";
import { paletteItems } from "@/features/github/paletteItems";
import { FilePath } from "./FilePath";
import { cancelPaletteQuery, queryPalette } from "./query";

export type PaletteAction = {
  id: string;
  title: string;
  group: string;
  keywords?: readonly string[];
  disabledReason?: string;
  trailing?: string;
  shortcutLabel?: string | null;
  icon?: ComponentProps<typeof Icon>["icon"];
  run(): void;
};

type Props = {
  initialMode: "commands" | "files" | "content";
  actions: readonly PaletteAction[];
  root: string | null;
  /** The folder on screen. Its repository on GitHub is searched too. */
  folder?: string | null;
  env: WorkspaceEnv;
  showHidden: boolean;
  themes?: readonly PaletteTheme[];
  themeId?: string;
  onPreviewTheme?: (id: string | null) => void;
  onCommitTheme?: (id: string) => void;
  insertCommand?: ((command: string) => void) | null;
  onOpenFile: (
    path: string,
    line?: number,
    column?: number,
    side?: boolean,
  ) => void;
  onOpenContentHit?: (path: string, line: number) => void;
  onDismiss: () => void;
};

type Row = {
  id: string;
  content(): JSX.Element;
  select?: (side: boolean) => void;
  theme?: string;
  file?: boolean;
};
type Group = {
  key?: string;
  heading?: string;
  rows: readonly Row[];
  status?: string;
};
type SearchMode = PaletteRows_Serialize["mode"];
type CachedResult = {
  scope: string;
  request: object;
  result: PaletteRows_Serialize;
};

const COMMAND_GROUPS = [
  "Sessions",
  "General",
  "Spaces",
  "Tabs",
  "Panes",
  "Git",
  "Search",
  "View",
  "AI",
];
const PLACEHOLDER = {
  commands: "Type a command, / for files, > for history, # to find in files",
  help: "Type a command, / for files, > for history, # to find in files",
  files: "Go to file… (add :line to jump)",
  content: "Find text in files…",
  history: "Search command history…",
  themes: "Search themes…",
};

function searchMode(query: string, base: PaletteBase, page: PalettePage) {
  if (page === "themes") return "themes";
  if (query.startsWith("#")) return "content";
  if (query.startsWith(">")) return "history";
  if (query.startsWith("?")) return "help";
  if (base === "files" || query.startsWith("/")) return "files";
  return "commands";
}

export function ShellPalette(props: Props) {
  const listId = createUniqueId();
  const initialQuery = (mode: Props["initialMode"]) =>
    mode === "content" ? "#" : "";
  const [query, setQuery] = createSignal(
    initialQuery(untrack(() => props.initialMode)),
  );
  const [page, setPage] = createSignal<PalettePage>("root");
  const [results, setResults] = createSignal<
    Partial<Record<SearchMode, CachedResult>>
  >({});
  const [failure, setFailure] = createSignal<{
    request: object;
    reason: string;
  }>();
  let input: HTMLInputElement | undefined;
  let previousMode = untrack(() => props.initialMode);
  createEffect(
    () => props.initialMode,
    (next) => {
      if (next === previousMode) return;
      previousMode = next;
      setQuery(initialQuery(next));
      setPage("root");
      setSelected(undefined);
      input?.focus();
    },
  );
  const [selected, setSelected] = createSignal<string>();
  const [retry, setRetry] = createSignal(0);
  const base = (): PaletteBase =>
    props.initialMode === "files" ? "files" : "commands";
  const mode = createMemo(() => searchMode(query(), base(), page()));
  const actions = createMemo(
    () => new Map(props.actions.map((action) => [action.id, action])),
  );

  function closeThen(fn: () => void) {
    props.onDismiss();
    setTimeout(fn, 0);
  }

  function changePage(next: PalettePage) {
    setPage(next);
    setQuery("");
    setSelected(undefined);
    input?.focus();
  }

  function runAction(action: PaletteAction) {
    if (action.id === "theme.pick") return changePage("themes");
    if (action.id === "search.content") return setQuery("#");
    if (action.id === "history.open") return setQuery(">");
    // Sessions have an order of their own and would push commands out.
    if (!action.id.startsWith("session:"))
      void commands.paletteRecordUse(action.id).catch(() => {});
    closeThen(action.run);
  }

  function openFile(
    path: string,
    line?: number,
    column?: number,
    side?: boolean,
    content = false,
  ) {
    const open = props.onOpenFile;
    const openContent = props.onOpenContentHit;
    closeThen(() => {
      if (content && line !== undefined && openContent) openContent(path, line);
      else open(path, line, column, side);
    });
  }

  createEffect(
    () =>
      mode() === "files" && props.root
        ? { root: props.root, env: props.env, hidden: props.showHidden }
        : undefined,
    (scope) => {
      if (!scope) return;
      const warm = (cancel: boolean) => {
        void commands
          .fsWarmIndex(
            scope.root,
            scope.env,
            scope.hidden,
            "palette-files-warm",
            cancel,
          )
          .catch(() => {});
      };
      warm(false);
      return () => warm(true);
    },
  );

  const scopeKey = () => {
    const env = props.env;
    return JSON.stringify([
      props.root,
      env.kind,
      env.kind === "wsl" ? env.distro : "",
      props.showHidden,
    ]);
  };
  const request = createMemo(() => {
    retry();
    const currentMode = mode();
    if (
      (currentMode === "history" && !props.insertCommand) ||
      (currentMode === "files" && !props.root) ||
      (currentMode === "content" &&
        (!props.root || query().slice(1).trim().length < 2))
    )
      return;
    return {
      scopeKey: scopeKey(),
      native: {
        query: query(),
        base: base(),
        page: page(),
        commands: currentMode === "commands" ? props.actions : undefined,
        themes: currentMode === "themes" ? props.themes : undefined,
      },
      scope: {
        root: props.root,
        workspace: props.env,
        showHidden: props.showHidden,
      },
      delay:
        currentMode === "content" ? 140 : currentMode === "history" ? 80 : 0,
    };
  });

  const failed = () => {
    const current = request();
    return current !== undefined && failure()?.request === current;
  };

  let inFlight: object | undefined;
  createEffect(request, (requested) => {
    setSelected(undefined);
    if (inFlight && (!requested || requested.delay)) {
      inFlight = undefined;
      void cancelPaletteQuery().catch(() => {});
    }
    if (!requested) return;
    const { native, scope, delay } = requested;
    let active = true;
    const search = async () => {
      inFlight = requested;
      try {
        const result = await queryPalette(native, scope);
        if (active && result)
          setResults((previous) => ({
            ...previous,
            [result.mode]: {
              scope: requested.scopeKey,
              request: requested,
              result,
            },
          }));
      } catch (error) {
        if (active)
          setFailure({ request: requested, reason: errorText(error) });
      } finally {
        if (inFlight === requested) inFlight = undefined;
      }
    };
    let timer: ReturnType<typeof setTimeout> | undefined;
    if (delay) {
      timer = setTimeout(search, delay);
    } else {
      void search();
    }
    return () => {
      active = false;
      clearTimeout(timer);
    };
  });

  const items = paletteItems({
    query: () =>
      mode() === "commands" || mode() === "content" ? query() : undefined,
    folder: () => props.folder,
    env: () => props.env,
    close: closeThen,
  });
  const searched = createMemo<readonly Group[]>(() => {
    const currentMode = mode();
    const cached = results()[currentMode];
    const rows = cached?.scope === scopeKey() ? cached.result : undefined;
    const error: Group = {
      key: "error",
      status: `Search failed: ${failure()?.reason}`,
      rows: [
        {
          id: "retry",
          content: () => "Retry",
          select: () => setRetry((value) => value + 1),
        },
      ],
    };
    switch (currentMode) {
      case "commands": {
        if (failed()) return [error];
        if (rows?.mode !== "commands") return [];
        const grouped = new Map<string, Row[]>();
        const candidates = rows.rows.flatMap((id) => {
          const action = actions().get(id);
          return action ? [action] : [];
        });
        for (const action of candidates) {
          const right =
            action.disabledReason ?? action.trailing ?? action.shortcutLabel;
          const row: Row = {
            id: action.id,
            select: action.disabledReason ? undefined : () => runAction(action),
            content: () => (
              <>
                <Show
                  when={action.icon}
                  fallback={<span class="size-4 shrink-0" />}
                >
                  {(icon) => <PaletteIcon icon={icon()} />}
                </Show>
                <span class="truncate">{action.title}</span>
                <Show when={right}>
                  <Shortcut
                    class={
                      right === action.shortcutLabel ? "" : "tracking-normal"
                    }
                  >
                    {right}
                  </Shortcut>
                </Show>
              </>
            ),
          };
          const group = grouped.get(action.group);
          if (group) group.push(row);
          else grouped.set(action.group, [row]);
        }
        return [...new Set([...COMMAND_GROUPS, ...grouped.keys()])].flatMap(
          (heading) => {
            const group = grouped.get(heading);
            return group ? [{ heading, rows: group }] : [];
          },
        );
      }
      case "themes": {
        const themes = new Map(props.themes?.map((theme) => [theme.id, theme]));
        const back: Row = {
          id: "theme:back",
          content: () => (
            <>
              <PaletteIcon icon={ArrowTurnBackwardIcon} />
              <span>Back</span>
            </>
          ),
          select: () => changePage("root"),
        };
        if (failed()) return [{ heading: "Themes", rows: [back] }, error];
        const items: Row[] = [back];
        if (rows?.mode === "themes") {
          for (const id of rows.rows) {
            const theme = themes.get(id);
            if (!theme) continue;
            items.push({
              id: `theme:${id}`,
              theme: id,
              content: () => (
                <>
                  <span class="size-4 shrink-0" />
                  <span class="truncate">{theme.name}</span>
                  <Show when={props.themeId === id}>
                    <PaletteIcon
                      icon={Tick02Icon}
                      class="ml-auto text-muted-foreground"
                    />
                  </Show>
                </>
              ),
              select: () => {
                props.onCommitTheme?.(id);
                props.onDismiss();
              },
            });
          }
        }
        return [
          {
            heading: "Themes",
            rows: items,
            status: rows && items.length === 1 ? "No themes" : undefined,
          },
        ];
      }
      case "files": {
        const heading = "Files";
        if (!props.root)
          return [
            { heading, rows: [], status: "Open a folder to search its files" },
          ];
        if (failed()) return [{ ...error, heading }];
        if (rows?.mode !== "files") {
          return [
            {
              heading,
              rows: [],
              status: (base() === "commands"
                ? query().slice(1)
                : query()
              ).trim()
                ? "Searching…"
                : undefined,
            },
          ];
        }
        const line = rows.target.line ?? undefined;
        const items = rows.rows.map(
          (hit): Row => ({
            id: `file:${hit.path}`,
            file: true,
            content: () => (
              <>
                <FileIcon name={hit.name} class="size-4 shrink-0" />
                <FilePath path={hit.rel || hit.name} indices={hit.indices} />
                <Show when={line !== undefined}>
                  <Shortcut class="font-mono tracking-normal">:{line}</Shortcut>
                </Show>
              </>
            ),
            select: (side) =>
              openFile(hit.path, line, rows.target.column ?? undefined, side),
          }),
        );
        return [
          {
            key: "files",
            heading:
              !rows.target.query && items.length ? "Recent files" : heading,
            rows: items,
            status: items.length
              ? undefined
              : rows.target.query
                ? "No matching files"
                : "Type a file name",
          },
        ];
      }
      case "content": {
        const heading = "Contents";
        if (!props.root)
          return [
            { heading, rows: [], status: "Open a folder to search its files" },
          ];
        if (query().slice(1).trim().length < 2)
          return [{ heading, rows: [], status: "Type at least 2 characters" }];
        if (failed()) return [{ ...error, heading }];
        const items =
          rows?.mode === "content"
            ? rows.rows.map(
                (hit): Row => ({
                  id: `content:${hit.path}:${hit.line}`,
                  content: () => (
                    <>
                      <FileIcon
                        name={hit.rel.split(/[\\/]/).at(-1) || hit.rel}
                        class="size-4 shrink-0"
                      />
                      <span class="min-w-0 flex-1 truncate font-mono text-[11.5px]">
                        {hit.text.trim()}
                      </span>
                      <span class="ml-auto max-w-64 shrink-0 truncate text-[11px] font-normal text-muted-foreground">
                        {hit.rel}:{hit.line}
                      </span>
                    </>
                  ),
                  select: () =>
                    openFile(hit.path, hit.line, undefined, undefined, true),
                }),
              )
            : [];
        return [
          {
            heading,
            rows: items,
            status: items.length
              ? undefined
              : rows
                ? "No matches"
                : "Searching…",
          },
        ];
      }
      case "history": {
        const heading = "Command history";
        const insert = props.insertCommand;
        if (!insert)
          return [
            { heading, rows: [], status: "Open a terminal to run history" },
          ];
        if (failed()) return [{ ...error, heading }];
        const items =
          rows?.mode === "history"
            ? rows.rows.map(
                (command): Row => ({
                  id: `history:${command}`,
                  content: () => (
                    <>
                      <PaletteIcon icon={TerminalIcon} />
                      <span class="min-w-0 flex-1 truncate font-mono text-[11.5px]">
                        {command}
                      </span>
                    </>
                  ),
                  select: () => closeThen(() => insert(command)),
                }),
              )
            : [];
        return [
          {
            heading,
            rows: items,
            status: items.length
              ? undefined
              : rows
                ? "No history"
                : "Searching…",
          },
        ];
      }
      case "help":
        if (failed()) return [{ ...error, heading: "Search modes" }];
        return [
          {
            heading: "Search modes",
            rows:
              rows?.mode === "help"
                ? rows.hints.map(
                    (hint): Row => ({
                      id: `hint:${hint.sigil}`,
                      content: () => (
                        <>
                          <KeyHint>{hint.sigil}</KeyHint>
                          <span>{hint.label}</span>
                        </>
                      ),
                      select: () => {
                        setQuery(hint.sigil);
                        input?.focus();
                      },
                    }),
                  )
                : [],
          },
        ];
    }
  });

  const groups = createMemo<readonly Group[]>(() => {
    const own = searched();
    const found = items();
    if (!found) return own;
    return found.first ? [found.group, ...own] : [...own, found.group];
  });

  const selectable = createMemo(() =>
    groups().flatMap(({ rows }) => rows.filter((row) => row.select)),
  );
  const active = createMemo(
    () => selectable().find((row) => row.id === selected()) ?? selectable()[0],
  );
  const selectedId = () => {
    const row = active();
    return row && optionId(row);
  };
  const optionId = (row: Row) => `${listId}-${encodeURIComponent(row.id)}`;

  createEffect(
    () => ({ inThemes: page() === "themes", theme: active()?.theme }),
    ({ inThemes, theme }) => {
      if (!inThemes) return;
      const preview = props.onPreviewTheme;
      if (!preview) return;
      if (theme === undefined) {
        preview(null);
        return;
      }
      const timer = setTimeout(() => preview(theme), 140);
      return () => clearTimeout(timer);
    },
  );
  createEffect(
    () => page() === "themes",
    (inThemes) => {
      if (inThemes) return () => props.onPreviewTheme?.(null);
    },
  );

  onCleanup(() => {
    if (inFlight) void cancelPaletteQuery().catch(() => {});
  });
  function keyDown(event: KeyboardEvent) {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === "Backspace" && page() === "themes" && !query()) {
      event.preventDefault();
      event.stopPropagation();
      changePage("root");
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
      if (
        failed() ||
        results()[mode()]?.request === request() ||
        active()?.id.startsWith("github:")
      ) {
        active()?.select?.(event.metaKey || event.ctrlKey);
      }
      return;
    }
    const previous =
      event.key === "ArrowUp" ||
      (event.ctrlKey && (event.key === "p" || event.key === "k"));
    const following =
      event.key === "ArrowDown" ||
      (event.ctrlKey && (event.key === "n" || event.key === "j"));
    const first = event.key === "Home" || (event.metaKey && previous);
    const last = event.key === "End" || (event.metaKey && following);
    const current = active();
    if (!(first || last || previous || following) || !current) return;
    event.preventDefault();
    event.stopPropagation();
    const rows = selectable();
    const direction = previous ? -1 : 1;
    let next = first
      ? rows[0]
      : last
        ? rows[rows.length - 1]
        : rows[(rows.indexOf(current) + direction + rows.length) % rows.length];
    if (event.altKey && !first && !last) {
      const grouped = groups();
      const groupIndex = grouped.findIndex(({ rows }) =>
        rows.includes(current),
      );
      const adjacent = previous
        ? grouped.slice(0, groupIndex).reverse()
        : grouped.slice(groupIndex + 1);
      next =
        adjacent.flatMap(
          ({ rows }) => rows.find((row) => row.select) ?? [],
        )[0] ?? next;
    }
    setSelected(next.id);
    document
      .getElementById(optionId(next))
      ?.scrollIntoView?.({ block: "nearest" });
  }

  return (
    <Dialog
      title="Command Palette"
      hideHeader
      showCloseButton={false}
      description="Run a command, switch theme, or search your workspace."
      shortcutScope="command-palette"
      initialFocus={() => input}
      onDismiss={props.onDismiss}
      onEscapeKeyDown={(event) => {
        if (event.isComposing || event.keyCode === 229) {
          event.preventDefault();
        } else if (page() === "themes") {
          event.preventDefault();
          changePage("root");
        }
      }}
      onKeyDown={keyDown}
      class="top-[max(16px,calc(50vh-236px))] w-[min(680px,calc(100vw-32px))] max-w-none translate-y-0 overflow-hidden p-0 sm:max-w-none"
    >
      <div class="flex flex-col overflow-hidden rounded-4xl p-1">
        <div class="p-1 pb-0">
          <div class="relative flex h-9 w-full items-center gap-2 rounded-4xl border border-transparent bg-input/50 px-3">
            <Icon
              icon={SearchIcon}
              size={16}
              strokeWidth={2}
              class="shrink-0 opacity-50"
            />
            <input
              ref={input}
              id="terax-command-palette-input"
              type="text"
              role="combobox"
              aria-label="Search commands and workspace"
              aria-autocomplete="list"
              aria-expanded="true"
              aria-controls={listId}
              aria-activedescendant={selectedId()}
              value={query()}
              placeholder={PLACEHOLDER[mode()]}
              onInput={(event) => setQuery(event.currentTarget.value)}
              class="w-full text-sm outline-hidden placeholder:text-muted-foreground"
            />
          </div>
        </div>
        <div
          id={listId}
          role="listbox"
          data-slot="scroll-area-viewport"
          aria-label="Results"
          class={[
            "scroll-py-1 overflow-x-hidden overflow-y-auto pr-3",
            mode() === "files"
              ? "h-[min(372px,calc(100vh-120px))]"
              : "max-h-[min(420px,calc(100vh-88px))]",
          ]}
        >
          <For each={groups()} keyed={(group) => group.key ?? group.heading}>
            {(group) => (
              // biome-ignore lint/a11y/useSemanticElements: A listbox group organizes options without introducing form controls.
              <div
                role="group"
                aria-label={group().heading}
                class="overflow-hidden p-1.5 text-foreground"
              >
                <Show when={group().heading}>
                  <div
                    aria-hidden="true"
                    class="px-3 py-2 text-xs font-medium text-muted-foreground"
                  >
                    {group().heading}
                  </div>
                </Show>
                <Show when={group().status}>
                  <div
                    role="status"
                    class={[
                      "flex items-center gap-2 px-3 py-2 text-[12.5px]",
                      failed() ? "text-destructive" : "text-muted-foreground",
                    ]}
                  >
                    <Show when={failed()}>
                      <PaletteIcon
                        icon={AlertCircleIcon}
                        class="text-destructive"
                      />
                    </Show>
                    {group().status}
                  </div>
                </Show>
                <For each={group().rows} keyed={(row) => row.id}>
                  {(row) => (
                    <button
                      type="button"
                      tabindex={-1}
                      id={optionId(row())}
                      role="option"
                      aria-selected={
                        active()?.id === row().id ? "true" : "false"
                      }
                      aria-disabled={row().select ? undefined : "true"}
                      disabled={!row().select}
                      onMouseDown={(event) => event.preventDefault()}
                      onPointerMove={() => {
                        if (row().select) setSelected(row().id);
                      }}
                      onClick={(event) =>
                        row().select?.(event.metaKey || event.ctrlKey)
                      }
                      class={[
                        "group/command-item relative flex w-full cursor-default items-center rounded-3xl px-3 text-left text-[12.5px] font-medium outline-hidden select-none aria-selected:bg-muted aria-selected:text-foreground disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0",
                        row().file ? "h-9 gap-2.5" : "gap-2 py-2",
                      ]}
                    >
                      {row().content()}
                    </button>
                  )}
                </For>
              </div>
            )}
          </For>
          <Show
            when={
              mode() === "commands" &&
              results().commands?.scope === scopeKey() &&
              groups().length === 0
            }
          >
            <div
              role="status"
              class="flex flex-col items-center gap-2 px-4 py-10 text-center text-sm text-muted-foreground"
            >
              <Icon icon={CommandIcon} size={18} strokeWidth={1.5} />
              <span>No commands found. Type ? to see search modes.</span>
            </div>
          </Show>
        </div>
        <Show when={mode() === "files"}>
          <div class="flex h-8 shrink-0 items-center gap-4 border-t border-border/50 px-4 text-[11px] text-muted-foreground">
            <span class="inline-flex items-center gap-1.5">
              <KeyHint footer>↑↓</KeyHint>navigate
            </span>
            <span class="inline-flex items-center gap-1.5">
              <KeyHint footer>↵</KeyHint>open
            </span>
            <span class="inline-flex items-center gap-1.5">
              <KeyHint footer>:42</KeyHint>go to line
            </span>
          </div>
        </Show>
      </div>
    </Dialog>
  );
}

function PaletteIcon(props: {
  icon: ComponentProps<typeof Icon>["icon"];
  class?: string;
}) {
  return (
    <Icon
      icon={props.icon}
      size={16}
      strokeWidth={1.75}
      class={
        props.class ??
        "text-muted-foreground group-aria-selected/command-item:text-foreground"
      }
    />
  );
}

function Shortcut(props: { class?: string; children: JSX.Element }) {
  return (
    <span
      class={[
        "ml-auto max-w-[50%] shrink-0 truncate pl-3 text-xs text-muted-foreground group-aria-selected/command-item:text-foreground",
        props.class || "tracking-widest",
      ]}
    >
      {props.children}
    </span>
  );
}

function KeyHint(props: { children: JSX.Element; footer?: boolean }) {
  return (
    <kbd
      class={[
        "rounded bg-muted px-1.5 py-0.5 font-mono",
        props.footer ? "text-[10.5px]" : "text-[11px]",
      ]}
    >
      {props.children}
    </kbd>
  );
}
