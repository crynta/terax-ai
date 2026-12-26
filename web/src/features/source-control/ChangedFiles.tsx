import type { GitChangedFile_Serialize, WorkspaceEnv } from "@/core/commands";
import { hostRevealPath, revealLabel } from "@/core/desktopPaths";
import { IS_WINDOWS } from "@/core/platform";
import { writeClipboardText } from "@/core/textClipboard";
import { ScmTooltip } from "@/features/source-control/ScmTooltip";
import { Button } from "@/ui/button";
import { Checkbox } from "@/ui/checkbox";
import { FileIcon } from "@/ui/FileIcon";
import { Icon } from "@/ui/Icon";
import { type MenuAction, MenuActions } from "@/ui/menu-items";
import { type MenuAnchor, MenuPopup } from "@/ui/menu-popup";
import {
  VirtualList,
  type VirtualListHandle,
} from "@/ui/virtual-list/VirtualList";
import {
  MoreHorizontalIcon,
  RemoveSquareIcon,
} from "@hugeicons/core-free-icons";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { createMemo, createSignal, createUniqueId, Show } from "solid-js";
import type { HunkTarget } from "./HunkDialog";

type ChangedFile = GitChangedFile_Serialize;
type Props = {
  repoRoot: string;
  workspace: WorkspaceEnv | null;
  files: readonly ChangedFile[];
  /** Lines since the last commit. */
  added?: number;
  removed?: number;
  onReview?(): void;
  selected?: string;
  busy: boolean;
  truncated: boolean;
  onRefresh(): void;
  onStage(paths: string[], unstage: boolean): void;
  onDiscard(files: readonly ChangedFile[]): void;
  onOpen(file: ChangedFile, staged: boolean): void;
  onHunks(target: HunkTarget): void;
  onOpenFile?(path: string): void;
  onError(error: unknown): void;
};

const lines = new Intl.NumberFormat("en", { notation: "compact" });

const accent: Record<string, string> = {
  A: "bg-emerald-500/85",
  "?": "bg-emerald-500/85",
  M: "bg-amber-500/85",
  D: "bg-rose-500/85",
  R: "bg-sky-500/85",
  U: "bg-rose-500/85",
};

export function fileName(path: string, windows: boolean) {
  return (
    path
      .split(windows ? /[\\/]/ : "/")
      .filter(Boolean)
      .at(-1) ?? path
  );
}

function stageState(file: ChangedFile) {
  return file.staged && (file.unstaged || file.untracked)
    ? "indeterminate"
    : file.staged;
}

function hasWorktreeChanges(file: ChangedFile) {
  return file.unstaged || file.untracked;
}

function unstagePaths(files: readonly ChangedFile[]): string[] {
  const paths = new Set<string>();
  for (const file of files) {
    paths.add(file.path);
    if (file.indexStatus === "R" && file.originalPath) {
      paths.add(file.originalPath);
    }
  }
  return [...paths];
}

/** Both sides changed it, and nobody has decided yet. */
export function conflicted({ indexStatus, worktreeStatus }: ChangedFile) {
  return (
    indexStatus === "U" ||
    worktreeStatus === "U" ||
    (indexStatus === worktreeStatus && /[AD]/.test(indexStatus))
  );
}

type FileMenu = { path: string; anchor: MenuAnchor };

export function ChangedFiles(props: Props) {
  const [focused, setFocused] = createSignal<string>();
  const [menu, setMenu] = createSignal<FileMenu>();
  const [menuOpen, setMenuOpen] = createSignal(false);
  function openMenu(file: ChangedFile, anchor: MenuAnchor) {
    setFocused(file.path);
    setMenu({ path: file.path, anchor });
    setMenuOpen(true);
  }
  const stageAllId = createUniqueId();
  const menuId = createUniqueId();
  const dropdownPath = () =>
    menuOpen() && menu()?.anchor.x === undefined ? menu()?.path : undefined;
  const rowId = (path: string) => `${stageAllId}-${encodeURIComponent(path)}`;
  let view: HTMLDivElement | undefined;
  let list: VirtualListHandle | undefined;
  const paths = createMemo(
    () => new Map(props.files.map((file, index) => [file.path, index])),
  );
  const windows = () => IS_WINDOWS && props.workspace?.kind !== "wsl";
  const worktreeFiles = createMemo(() =>
    props.files.filter(hasWorktreeChanges),
  );
  const stageAllState = createMemo(() => {
    const staged = props.files.some((file) => file.staged);
    return staged && props.files.some(hasWorktreeChanges)
      ? "indeterminate"
      : staged;
  });

  function toggleFile(file: ChangedFile) {
    const unstage = stageState(file) === true;
    props.onStage(unstage ? unstagePaths([file]) : [file.path], unstage);
  }

  function toggleAll() {
    const unstage = stageAllState() === true;
    const targets = props.files.filter(
      unstage ? (file) => file.staged : hasWorktreeChanges,
    );
    props.onStage(
      unstage ? unstagePaths(targets) : targets.map((file) => file.path),
      unstage,
    );
  }

  function activate(file: ChangedFile) {
    setFocused(file.path);
    props.onOpen(file, !hasWorktreeChanges(file));
  }

  const actions = createMemo<MenuAction[]>(() => {
    const target = menu();
    const index = target ? paths().get(target.path) : undefined;
    if (index === undefined) return [];
    const file = props.files[index];
    const available = hasWorktreeChanges(file);
    const relative = windows() ? file.path.replaceAll("\\", "/") : file.path;
    const root = windows()
      ? props.repoRoot.replaceAll("\\", "/")
      : props.repoRoot;
    const absolute = `${root.replace(/\/$/, "")}/${relative}`;
    const reveal = hostRevealPath(absolute, props.workspace);
    const exists =
      file.worktreeStatus !== "D" && !(file.indexStatus === "D" && !available);
    const items: MenuAction[] = [
      { label: "Open Diff", select: () => activate(file) },
    ];
    if (file.staged && available)
      items.push({
        label: "Open Staged Diff",
        select: () => props.onOpen(file, true),
      });
    if (props.onOpenFile && exists)
      items.push({
        label: "Open File",
        select: () => props.onOpenFile?.(absolute),
      });
    items.push({ label: "Change actions", kind: "separator" });
    if (available)
      items.push({
        label: "Stage",
        disabled: props.busy,
        select: () => props.onStage([file.path], false),
      });
    if (file.staged)
      items.push({
        label: "Unstage",
        disabled: props.busy,
        select: () => props.onStage(unstagePaths([file]), true),
      });
    if (available)
      items.push({
        label: "Discard Changes",
        destructive: true,
        disabled: props.busy,
        select: () => props.onDiscard([file]),
      });
    if ((available && !file.untracked) || file.staged)
      items.push({ label: "Hunk actions", kind: "separator" });
    if (available && !file.untracked)
      items.push({
        label: "Manage Unstaged Hunks…",
        disabled: props.busy,
        select: () => props.onHunks({ file, staged: false }),
      });
    if (file.staged)
      items.push({
        label: "Manage Staged Hunks…",
        disabled: props.busy,
        select: () => props.onHunks({ file, staged: true }),
      });
    items.push(
      { label: "Copy paths", kind: "separator" },
      {
        label: "Copy Relative Path",
        select: () => void writeClipboardText(relative).catch(props.onError),
      },
      {
        label: "Copy Absolute Path",
        select: () => void writeClipboardText(absolute).catch(props.onError),
      },
    );
    if (exists && reveal)
      items.push(
        { label: "Reveal path", kind: "separator" },
        {
          label: revealLabel,
          select: () => void revealItemInDir(reveal).catch(props.onError),
        },
      );
    return items;
  });

  return (
    <VirtualList
      class="group/files min-h-0 flex-1 overflow-x-hidden px-2 pb-2 outline-none [scrollbar-gutter:stable]"
      role="listbox"
      aria-label="Changed files"
      aria-activedescendant={
        paths().has(focused() ?? "") ? rowId(focused() ?? "") : undefined
      }
      tabindex={0}
      elementRef={(element) => {
        view = element;
      }}
      listRef={(handle) => {
        list = handle;
      }}
      items={props.files}
      getKey={(file) => file.path}
      rowHeight={30}
      onFocus={(event) => {
        // Whoever comes with the keyboard sees where they are.
        if (
          event.target === view &&
          view.matches(":focus-visible") &&
          !paths().has(focused() ?? "")
        )
          setFocused(props.files[0]?.path);
      }}
      onKeyDown={(event) => {
        if (event.target !== view || !props.files.length) return;
        const meta = event.metaKey || event.ctrlKey;
        if (meta && event.key.toLowerCase() === "r") {
          event.preventDefault();
          props.onRefresh();
          return;
        }
        if (meta || event.altKey) return;
        const current = paths().get(focused() ?? "") ?? -1;
        let index = current;
        switch (event.key) {
          case "ArrowDown":
            index = Math.min(props.files.length - 1, current + 1);
            break;
          case "ArrowUp":
            index =
              current < 0 ? props.files.length - 1 : Math.max(0, current - 1);
            break;
          case "Home":
            index = 0;
            break;
          case "End":
            index = props.files.length - 1;
            break;
          case "Enter":
            if (current >= 0) activate(props.files[current]);
            break;
          case "s":
          case "S":
          case " ":
            if (current >= 0 && !props.busy) toggleFile(props.files[current]);
            break;
          case "d":
          case "D":
          case "Delete":
          case "Backspace":
            if (
              current >= 0 &&
              !props.busy &&
              hasWorktreeChanges(props.files[current])
            )
              props.onDiscard([props.files[current]]);
            break;
          case "ContextMenu":
          case "F10": {
            if (event.key === "F10" && !event.shiftKey) return;
            if (current >= 0) {
              const row = view?.querySelector(
                `[data-virtual-row-index="${current}"]`,
              );
              const rect =
                row?.getBoundingClientRect() ?? view?.getBoundingClientRect();
              if (rect)
                openMenu(props.files[current], {
                  trigger: view,
                  x: rect.left + 8,
                  y: rect.bottom,
                });
            }
            break;
          }
          default:
            return;
        }
        event.preventDefault();
        if (index !== current) {
          setFocused(props.files[index].path);
          list?.scrollToIndex(index);
        }
      }}
      before={
        <div class="group @container flex h-9 items-center gap-1.5 pl-1.5 pr-1">
          <span class="shrink-0 text-[11.5px] font-medium text-muted-foreground">
            Changes{" "}
            <span class="tabular-nums opacity-70">{props.files.length}</span>
          </span>
          <Show when={(props.added ?? 0) + (props.removed ?? 0)}>
            <span class="flex shrink-0 gap-1.5 text-[11px] tabular-nums @max-[14.5rem]:hidden">
              <span class="text-emerald-600 dark:text-emerald-400">
                +{lines.format(props.added ?? 0)}
              </span>
              <span class="text-rose-600 dark:text-rose-400">
                −{lines.format(props.removed ?? 0)}
              </span>
            </span>
          </Show>
          <Button
            type="button"
            size="icon-xs"
            variant="ghost"
            class="size-5 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 @max-[16rem]:hidden"
            aria-label="Discard all unstaged changes"
            title="Discard all unstaged changes"
            disabled={props.busy || props.truncated || !worktreeFiles().length}
            onClick={() => props.onDiscard(worktreeFiles())}
          >
            <Icon icon={RemoveSquareIcon} size={11} />
          </Button>
          <Show when={props.onReview}>
            {(review) => (
              <Button
                type="button"
                size="xs"
                variant="ghost"
                class="ml-auto h-6 px-1.5 text-xs text-muted-foreground hover:text-foreground"
                onClick={() => review()()}
              >
                Review
              </Button>
            )}
          </Show>
          <Checkbox
            id={stageAllId}
            aria-label="Stage all changes"
            title="Stage all changes"
            class={["mr-1 size-3.5", !props.onReview && "ml-auto"]}
            checked={stageAllState()}
            disabled={props.busy || props.truncated}
            onCheckedChange={toggleAll}
          />
          <MenuPopup
            id={menuId}
            anchor={menuOpen() ? menu()?.anchor : undefined}
            class="[--menu-content-min-width:11rem] rounded-2xl p-1"
            onClose={() => setMenuOpen(false)}
            onExit={() => setMenu(undefined)}
          >
            {() => (
              <MenuActions
                actions={actions}
                itemClass="rounded-xl px-2.5 py-1.5 text-xs gap-2"
              />
            )}
          </MenuPopup>
        </div>
      }
    >
      {(file) => (
        <FileRow
          id={rowId(file.path)}
          file={file}
          openMenuId={dropdownPath() === file.path ? menuId : undefined}
          windows={windows()}
          focused={focused() === file.path}
          selected={props.selected === file.path}
          busy={props.busy}
          onOpen={() => activate(file)}
          onStage={() => toggleFile(file)}
          onDiscard={() => props.onDiscard([file])}
          onMenu={(anchor) => openMenu(file, anchor)}
        />
      )}
    </VirtualList>
  );
}

function FileRow(props: {
  id: string;
  file: ChangedFile;
  openMenuId?: string;
  windows: boolean;
  focused: boolean;
  selected: boolean;
  busy: boolean;
  onOpen(): void;
  onStage(): void;
  onDiscard(): void;
  onMenu(anchor: MenuAnchor): void;
}) {
  const file = () => props.file;
  const name = () => fileName(file().path, props.windows);
  const pathLabel = () =>
    file().originalPath
      ? `${file().originalPath} → ${file().path}`
      : file().path.slice(0, -(name().length + 1));
  const code = () =>
    file().untracked
      ? "?"
      : hasWorktreeChanges(file())
        ? file().worktreeStatus
        : file().indexStatus;
  const state = () =>
    file().untracked
      ? "Untracked"
      : stageState(file()) === "indeterminate"
        ? "Partially staged"
        : file().staged
          ? "Staged"
          : "Unstaged";

  return (
    // biome-ignore lint/a11y/useFocusableInteractive: The listbox manages virtual row focus with aria-activedescendant.
    <div
      id={props.id}
      role="option"
      tabindex={-1}
      aria-selected={props.selected ? "true" : "false"}
      title={`${file().path}: ${state()}, ${file().statusLabel}`}
      class={[
        "group relative flex h-[30px] items-center gap-1 rounded-md px-2 hover:bg-accent/30",
        (props.focused || props.selected) &&
          "bg-accent/60 group-focus-within/files:bg-accent",
      ]}
      onContextMenu={(event) => {
        event.preventDefault();
        const bounds = event.currentTarget.getBoundingClientRect();
        const usePointer = event.clientX !== 0 || event.clientY !== 0;
        props.onMenu({
          trigger: event.currentTarget,
          x: usePointer ? event.clientX : bounds.left,
          y: usePointer ? event.clientY : bounds.bottom,
        });
      }}
    >
      <span
        aria-hidden="true"
        class={[
          "pointer-events-none absolute inset-y-1 left-0 w-0.5 rounded-full opacity-60 group-hover:opacity-100",
          accent[code()] ?? "bg-muted-foreground/40",
        ]}
      />
      <button
        type="button"
        tabindex={-1}
        aria-label={`Open diff for ${file().path}`}
        onClick={props.onOpen}
        class="flex min-w-0 flex-1 cursor-pointer items-center gap-2 text-left"
      >
        <FileIcon name={name()} class="size-4 shrink-0" />
        <span class="flex min-w-0 items-baseline gap-1.5">
          <span class="max-w-[80%] shrink-0 truncate text-xs font-medium">
            {name()}
          </span>
          <Show when={pathLabel()}>
            {(path) => (
              <span class="min-w-0 shrink truncate text-[10.5px] text-muted-foreground/75">
                {path()}
              </span>
            )}
          </Show>
        </span>
      </button>
      <div class="hidden items-center group-hover:flex group-focus-within:flex has-aria-expanded:flex">
        <Button
          type="button"
          tabindex={-1}
          size="icon-xs"
          variant="ghost"
          aria-label={`Actions for ${file().path}`}
          aria-haspopup="menu"
          aria-expanded={props.openMenuId ? "true" : "false"}
          aria-controls={props.openMenuId}
          class="size-5"
          onClick={(event) => props.onMenu({ trigger: event.currentTarget })}
          onKeyDown={(event) => {
            if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
            event.preventDefault();
            props.onMenu({
              trigger: event.currentTarget,
              initialFocus: event.key === "ArrowUp" ? "last" : "first",
            });
          }}
        >
          <Icon icon={MoreHorizontalIcon} size={12} />
        </Button>
        <Show when={hasWorktreeChanges(file())}>
          <ScmTooltip
            label={`Discard ${file().path}`}
            side="top"
            type="button"
            tabindex={-1}
            size="icon-xs"
            variant="ghost"
            class="size-5"
            aria-label={`Discard ${file().path}`}
            disabled={props.busy}
            onClick={props.onDiscard}
          >
            <Icon icon={RemoveSquareIcon} size={11} />
          </ScmTooltip>
        </Show>
      </div>
      <Show when={conflicted(file())}>
        <span class="shrink-0 px-1 text-[10.5px] font-medium text-rose-600 dark:text-rose-400">
          Conflict
        </span>
      </Show>
      <Checkbox
        checked={stageState(file())}
        tabindex={-1}
        class="size-3.5"
        aria-label={`${stageState(file()) === true ? "Unstage" : "Stage"} ${file().path}`}
        disabled={props.busy}
        onCheckedChange={props.onStage}
      />
    </div>
  );
}
