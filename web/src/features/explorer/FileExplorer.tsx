import {
  type CopyResult,
  commands,
  type GitCode,
  type Preferences,
  type SearchHit,
  type WorkspaceEnv,
} from "@/core/commands";
import { hostRevealPath, revealLabel } from "@/core/desktopPaths";
import { errorText } from "@/core/errorText";
import { parentDir } from "@/core/pathParent";
import { IS_MAC, IS_WINDOWS, isPrimaryModifierPressed } from "@/core/platform";
import { writeClipboardText } from "@/core/textClipboard";
import { excludeNestedSources } from "@/features/explorer/lib/batchMove";
import { Button } from "@/ui/button";
import { FileIcon, FolderIcon } from "@/ui/FileIcon";
import { Icon } from "@/ui/Icon";
import { type MenuAction, MenuActions } from "@/ui/menu-items";
import { type MenuAnchor, MenuPopup } from "@/ui/menu-popup";
import { type ToastId, toast } from "@/ui/toast";
import {
  VirtualList,
  type VirtualListHandle,
} from "@/ui/virtual-list/VirtualList";
import {
  ArrowRight01Icon,
  FileAddIcon,
  Folder01Icon,
  FolderAddIcon,
  Refresh01Icon,
  Search01Icon,
} from "@hugeicons/core-free-icons";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  createEffect,
  createMemo,
  createSignal,
  createUniqueId,
  onCleanup,
  Show,
  untrack,
} from "solid-js";
import { createExplorerDrag, type ExplorerPathDropTarget } from "./drag";
import { ExplorerSearch } from "./ExplorerSearch";
import { InlineName } from "./InlineName";
import {
  type Edit,
  equalTreeRows,
  type Row,
  rootName,
  rowKey,
  type TreeRows,
  treeRows,
} from "./tree";
import { useExplorer } from "./useExplorer";

export type FileExplorerHandle = {
  focus(): void;
  isFocused(): boolean;
  focusSearch(): void;
  reveal(path: string): void;
};

type Props = {
  rootPath: string | null;
  spaceId: string | null;
  workspace?: WorkspaceEnv | null;
  visible?: boolean;
  preferences: Preferences;
  activeFilePath?: string | null;
  onOpenFile(path: string, pin?: boolean): void;
  onRevealInTerminal?(path: string): void;
  onOpenInSourceControl?(path: string): void;
  onOpenGitHistory?(path: string): void;
  onAttachToAgent?(path: string): void;
  onPathRenamed?(
    from: string,
    to: string,
    workspace: WorkspaceEnv | null,
  ): void;
  onPathsDeleted?(paths: string[], workspace: WorkspaceEnv | null): void;
  canReplacePath?(
    path: string,
    workspace: WorkspaceEnv | null,
  ): boolean | Promise<boolean>;
  pathDropTarget?: ExplorerPathDropTarget;
  register?(handle: FileExplorerHandle | undefined): void;
  onError?(error: unknown): void;
};

type Target = { path: string; directory: boolean };
type Context = {
  anchor: MenuAnchor;
  target: Target | null;
  paths: string[];
  search: boolean;
};

type Scope = {
  rootPath: string;
  spaceId: string;
  workspace: WorkspaceEnv | null;
};

const gitText: Record<GitCode, string> = {
  M: "text-amber-700 dark:text-amber-200/85",
  A: "text-emerald-700 dark:text-[#73C991]/90",
  U: "text-emerald-700 dark:text-[#73C991]/90",
  R: "text-sky-700 dark:text-sky-300/85",
  D: "text-rose-700 dark:text-rose-200/80",
};

// Rust keeps one file clipboard per webview, shared across workspace changes.
// Only pastes queued behind a failed copy should skip the old contents.
type CopyFailure = { reason: unknown; reported: boolean };
let pendingFileClipboard: Promise<CopyFailure | undefined> | undefined;

export function FileExplorer(props: Props) {
  const scope = createMemo(
    (previous: Scope | null | undefined): Scope | null => {
      const { rootPath, spaceId, workspace } = props;
      if (!rootPath || !spaceId) return null;
      const envMatches =
        workspace?.kind === "wsl"
          ? previous?.workspace?.kind === "wsl" &&
            workspace.distro === previous.workspace.distro
          : previous?.workspace?.kind !== "wsl";
      if (
        previous?.rootPath === rootPath &&
        previous.spaceId === spaceId &&
        envMatches
      )
        return previous;
      return { rootPath, spaceId, workspace: workspace ?? null };
    },
  );
  return (
    <Show
      when={scope()}
      keyed
      fallback={
        <div class="flex h-full flex-col items-center justify-center gap-2 p-6 text-center">
          <Icon
            icon={Folder01Icon}
            size={24}
            strokeWidth={1.5}
            class="text-muted-foreground"
          />
          <div class="text-xs text-muted-foreground">No folder open</div>
        </div>
      }
    >
      {(scope) => <Explorer {...props} scope={scope} />}
    </Show>
  );
}

function Explorer(props: Props & { scope: Scope }) {
  const { rootPath, spaceId, workspace } = untrack(() => props.scope);
  const windows = IS_WINDOWS && workspace?.kind !== "wsl";
  const reportError = (error: unknown) => {
    if (props.onError) props.onError(error);
    else toast.error(errorText(error));
  };
  const explorer = useExplorer(
    {
      rootPath,
      spaceId,
      workspace,
      get visible() {
        return props.visible;
      },
      get preferences() {
        return props.preferences;
      },
    },
    reportError,
  );
  const root = () => explorer.meta()?.root ?? rootPath;
  const enabled = () => props.visible !== false && !!explorer.id();
  const expanded = createMemo(() => new Set(explorer.meta()?.expanded));
  const [edit, setEdit] = createSignal<Edit | null>(null);
  const [selected, setSelected] = createSignal<ReadonlySet<string>>(new Set());
  const [anchor, setAnchor] = createSignal<string | null>(null);
  const [selectWhenListed, setSelectWhenListed] = createSignal<string[]>([]);
  const [search, setSearch] = createSignal(false);
  const [query, setQuery] = createSignal("");
  const [context, setContext] = createSignal<Context>();
  const [contextOpen, setContextOpen] = createSignal(false);
  const [confirmDelete, setConfirmDelete] = createSignal(false);
  const [reveal, setReveal] = createSignal<string | null>(null);
  let viewport: HTMLElement | undefined;
  let container!: HTMLDivElement;
  let list: VirtualListHandle | undefined;
  let frame = 0;
  let focusFrame = 0;
  const rowId = (path: string) => `${treeId}-${tree().entryIndices.get(path)}`;
  const treeId = createUniqueId();
  let pasteBusy = false;
  let moving = false;
  let lastActivePath: string | null = null;
  let revealExpansion: string | undefined;
  let cancelConflict: (() => void) | undefined;

  const tree = createMemo((previous: TreeRows | undefined) => {
    const meta = explorer.meta() ?? {
      root: rootPath,
      expanded: [],
      preferences: untrack(() => props.preferences),
    };
    const next = treeRows(meta, explorer.nodes(), edit());
    return previous && equalTreeRows(previous, next) ? previous : next;
  });
  const editKey = () => {
    const current = edit();
    if (!current) return;
    return rowKey({
      kind: current.kind === "rename" ? "entry" : "create",
      path: current.path,
    });
  };
  const node = (path: string) => explorer.nodes()[path];
  const isDirectory = (path: string) =>
    path === root() || node(path)?.entry?.kind === "dir";
  const destinationDir = (path: string) =>
    isDirectory(path) ? path : parentDir(path, windows, root());
  const names = (path: string) =>
    node(path)?.entry?.name ?? rootName(path, windows);
  const keyPath = (path: string) =>
    windows ? path.replaceAll("\\", "/") : path;

  function focusTree() {
    viewport?.focus({ preventScroll: true });
  }

  function closeSearch() {
    setSearch(false);
    setQuery("");
    if (query().trim()) {
      cancelAnimationFrame(focusFrame);
      focusFrame = requestAnimationFrame(focusTree);
    } else focusTree();
  }

  function scrollTo(path: string, create = false) {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => {
      const index = create
        ? tree().rows.findIndex(
            (row) => row.kind === "create" && row.path === path,
          )
        : tree().rowIndices.get(path);
      if (index !== undefined && index >= 0) list?.scrollToIndex(index);
    });
  }

  function select(path: string, scroll = false) {
    setSelected(new Set([path]));
    setAnchor(path);
    if (scroll) scrollTo(path);
  }

  function selectWithModifiers(path: string, event: MouseEvent) {
    const modifier = isPrimaryModifierPressed(event);
    const start = tree().entryIndices.get(anchor() ?? "");
    const end = tree().entryIndices.get(path);
    if (event.shiftKey && start !== undefined && end !== undefined) {
      setSelected(
        new Set(
          tree()
            .entries.slice(Math.min(start, end), Math.max(start, end) + 1)
            .map((row) => row.path),
        ),
      );
    } else if (modifier) {
      const next = new Set(selected());
      if (next.has(path)) next.delete(path);
      else next.add(path);
      setSelected(next);
      setAnchor(next.has(path) ? path : ([...next].at(-1) ?? null));
    } else select(path);
  }

  function perform<T>(
    run: (id: string) => Promise<T>,
    message?: string,
    id = explorer.id(),
  ) {
    if (!id || !explorer.isCurrent(id)) return;
    void run(id).catch((error) => {
      if (explorer.isCurrent(id))
        reportError(message ? `${message}: ${errorText(error)}` : error);
    });
  }

  function refresh() {
    if (explorer.openingError()) explorer.retry();
    else perform((id) => commands.explorerRefresh(id, root()));
  }

  function expand(path: string, value: boolean, rootId?: string) {
    perform(
      (id) => commands.explorerSetExpanded(id, path, value),
      undefined,
      rootId,
    );
  }

  function beginCreate(path: string, directory: boolean) {
    if (!enabled() || (path !== root() && !isDirectory(path))) return;
    setEdit({ path, kind: directory ? "dir" : "file" });
    if (path !== root() && !expanded().has(path)) expand(path, true);
    scrollTo(path, true);
  }

  function beginRename(path: string) {
    if (!enabled() || !tree().entryIndices.has(path)) return;
    setEdit({ path, kind: "rename" });
    scrollTo(path);
  }

  function finishEdit(name?: string, restoreFocus = false) {
    const editing = edit();
    setEdit(null);
    if (restoreFocus) focusTree();
    if (!editing || !name) return;
    if (editing.kind === "rename") {
      perform(async (id) => {
        const to = await commands.explorerRename(id, editing.path, name);
        if (!to) return;
        if (explorer.isCurrent(id)) setSelectWhenListed([to]);
        props.onPathRenamed?.(editing.path, to, workspace);
      }, "Rename failed");
    } else {
      perform(
        (id) =>
          commands.explorerCreate(
            id,
            editing.path,
            name,
            editing.kind === "dir",
          ),
        "Create failed",
      );
    }
  }

  function chooseCopies(result: CopyResult, id: string) {
    if (!explorer.isCurrent(id)) return;
    if (result.failed.length) {
      const { source, message } = result.failed[0];
      toast.error(
        result.created.length
          ? "Some items could not be copied"
          : "Copy failed",
        {
          description: `${source}: ${errorText(message)}`,
        },
      );
    }
    if (result.created.length) setSelectWhenListed(result.created.map(keyPath));
  }

  function queueFileClipboard(
    action: "copy" | "paste",
    run: (id: string) => Promise<unknown>,
  ) {
    const id = explorer.id();
    const pasting = action === "paste";
    if (!id || !explorer.isCurrent(id) || (pasting && pasteBusy)) return;
    if (pasting) pasteBusy = true;
    const previous = pendingFileClipboard;
    const execute = async (): Promise<CopyFailure | undefined> => {
      const failure = previous && (await previous);
      if (pasting && failure) return failure;
      if (!explorer.isCurrent(id))
        return pasting
          ? undefined
          : { reason: "Source workspace changed", reported: false };
      try {
        await run(id);
      } catch (reason) {
        if (!pasting) return { reason, reported: false };
        if (explorer.isCurrent(id))
          reportError(`Paste failed: ${errorText(reason)}`);
      }
    };
    const pending = execute();
    pendingFileClipboard = pending;
    void pending.then((failure) => {
      if (pendingFileClipboard === pending) pendingFileClipboard = undefined;
      if (pasting) pasteBusy = false;
      if (failure && !failure.reported && explorer.isCurrent(id)) {
        failure.reported = true;
        reportError(`Could not copy files: ${errorText(failure.reason)}`);
      }
    });
  }

  function copyFiles(paths: string[]) {
    queueFileClipboard("copy", (id) =>
      commands.explorerClipboardSet(id, paths),
    );
  }

  function paste(directory: string | null) {
    queueFileClipboard("paste", async (id) => {
      if (directory && !isDirectory(directory))
        throw new Error("The destination folder is no longer available");
      const result = await commands.explorerPaste(id, directory);
      if (!explorer.isCurrent(id)) return;
      if (!result.created.length && !result.failed.length)
        toast.message("No files on the clipboard");
      else chooseCopies(result, id);
    });
  }

  function copy(
    sources: string[],
    destination: string,
    renameOnConflict: boolean,
  ) {
    perform(async (id) => {
      chooseCopies(
        await commands.explorerCopy(id, sources, destination, renameOnConflict),
        id,
      );
    }, "Copy failed");
  }

  function replaceConflict(name: string) {
    return new Promise<boolean>((resolve) => {
      let toastId: ToastId;
      let settled = false;
      const finish = (replace: boolean) => {
        if (settled) return;
        settled = true;
        cancelConflict = undefined;
        toast.dismiss(toastId);
        resolve(replace);
      };
      cancelConflict = () => finish(false);
      toastId = toast.warning(`"${name}" already exists`, {
        duration: Infinity,
        action: { label: "Replace", onClick: () => finish(true) },
        cancel: { label: "Skip", onClick: () => finish(false) },
        onDismiss: () => finish(false),
      });
    });
  }

  function move(sources: string[], hovered: string | null) {
    if (moving) return;
    perform(async (id) => {
      moving = true;
      let failed = 0;
      try {
        const moves = await commands.explorerPlanMove(
          id,
          sources,
          hovered,
          true,
        );
        for (const item of moves) {
          if (!explorer.isCurrent(id)) break;
          try {
            let result = await commands.explorerMove(
              id,
              item.from,
              item.to,
              null,
            );
            if (result.status === "conflict" && result.replaceable) {
              const allowed = async () => {
                const canReplace = await props.canReplacePath?.(
                  item.to,
                  workspace,
                );
                if (canReplace === false && explorer.isCurrent(id))
                  toast.warning("Close destination before replacing");
                return canReplace !== false;
              };
              if (
                !explorer.isCurrent(id) ||
                !(await allowed()) ||
                !explorer.isCurrent(id)
              )
                continue;
              if (
                !(await replaceConflict(item.name)) ||
                !explorer.isCurrent(id)
              )
                continue;
              if (!(await allowed()) || !explorer.isCurrent(id)) continue;
              result = await commands.explorerMove(
                id,
                item.from,
                item.to,
                result.token,
              );
            }
            if (result.status === "moved")
              props.onPathRenamed?.(item.from, item.to, workspace);
            else failed++;
          } catch {
            failed++;
          }
        }
        if (failed && explorer.isCurrent(id))
          reportError("Some items could not be moved");
      } finally {
        moving = false;
      }
    }, "Move failed");
  }

  const drag = createExplorerDrag({
    enabled: () => enabled() && !query().trim() && !edit(),
    viewport: () => viewport,
    target: ({ path }) => (path ? destinationDir(path) : root()),
    parent: (path) => parentDir(path, windows, root()),
    selected(path) {
      if (selected().has(path))
        return excludeNestedSources([...selected()], windows);
      select(path);
      return [path];
    },
    label: names,
    onInternalDrop(sources, { hit, destination }, copyDrop) {
      if (copyDrop) copy(sources, destination, true);
      else move(sources, hit.path);
    },
    onExternalDrop: (sources, destination) => copy(sources, destination, false),
    pathDropTarget: () => props.pathDropTarget,
    onError: reportError,
  });

  createEffect(
    () => {
      const path = drag.destination();
      return enabled() && path && path !== root() && !expanded().has(path)
        ? path
        : null;
    },
    (path) => {
      if (!path) return;
      const timer = setTimeout(() => expand(path, true), 700);
      return () => clearTimeout(timer);
    },
  );

  createEffect(
    () => enabled(),
    (active) => {
      if (active) return;
      cancelConflict?.();
      revealExpansion = undefined;
      setContextOpen(false);
      setEdit(null);
    },
  );

  const loaded = () => !!explorer.meta() && !!node(root())?.children;
  createEffect(
    () => [tree().rowIndices, loaded(), props.activeFilePath] as const,
    ([indices, ready, active]) => {
      if (!ready) return;
      const currentSelection = untrack(selected);
      const remaining = new Set(
        [...currentSelection].filter((path) => indices.has(path)),
      );
      if (remaining.size !== currentSelection.size) setSelected(remaining);
      const selectedPath = untrack(anchor);
      if (selectedPath && !remaining.has(selectedPath))
        setAnchor(remaining.size ? ([...remaining].at(-1) ?? null) : null);
      const currentEdit = untrack(edit);
      if (
        currentEdit &&
        (currentEdit.kind === "rename"
          ? !indices.has(currentEdit.path)
          : currentEdit.path !== untrack(root) &&
            !indices.has(currentEdit.path))
      )
        setEdit(null);
      const activePath = active ? keyPath(active) : null;
      if (
        activePath !== lastActivePath &&
        (!activePath || indices.has(activePath))
      ) {
        lastActivePath = activePath;
        if (activePath) select(activePath, true);
      }
    },
  );
  createEffect(
    () => {
      const paths = selectWhenListed();
      return paths.length
        ? paths.filter((path) => tree().rowIndices.has(path))
        : paths;
    },
    (visible) => {
      if (!visible.length) return;
      setSelectWhenListed([]);
      setSelected(new Set(visible));
      setAnchor(visible.at(-1) ?? null);
      scrollTo(visible[0]);
    },
  );

  const revealStep = createMemo(() => {
    const path = reveal();
    const meta = explorer.meta();
    const rootId = explorer.id();
    if (!path || !meta || !rootId || props.visible === false) return;
    if (tree().rowIndices.has(path)) return { path, select: true } as const;
    const parents: string[] = [];
    let parent = parentDir(path, windows);
    while (parent !== meta.root && parent !== path) {
      parents.unshift(parent);
      const next = parentDir(parent, windows);
      if (next === parent) return;
      parent = next;
    }
    if (parent !== meta.root) return;
    for (const directory of parents) {
      const entry = node(directory);
      if (entry?.entry?.kind !== "dir") return;
      if (!expanded().has(directory))
        return { path: directory, select: false, rootId } as const;
    }
  });
  createEffect(revealStep, (step) => {
    if (!step) return;
    if (step.select) {
      setReveal(null);
      revealExpansion = undefined;
      select(step.path, true);
    } else if (step.path !== revealExpansion) {
      revealExpansion = step.path;
      expand(step.path, true, step.rootId);
    }
  });
  createEffect(
    () => [tree(), edit()] as const,
    ([model, editing]) => {
      if (
        editing &&
        editing.kind !== "rename" &&
        model.rows.some(
          (row) => row.kind === "create" && row.path === editing.path,
        )
      )
        scrollTo(editing.path, true);
    },
  );

  createEffect(
    () => props.visible !== false,
    (visible) => {
      if (!visible) return;
      props.register?.({
        focus: focusTree,
        isFocused: () => container.contains(document.activeElement),
        focusSearch() {
          if (
            search() &&
            document.activeElement?.getAttribute("aria-label") ===
              "Search files"
          )
            closeSearch();
          else {
            setSearch(true);
            container
              .querySelector<HTMLInputElement>(
                'input[aria-label="Search files"]',
              )
              ?.focus();
          }
        },
        reveal(path) {
          closeSearch();
          revealExpansion = undefined;
          setReveal(keyPath(path));
        },
      });
      return () => props.register?.(undefined);
    },
  );
  onCleanup(() => {
    cancelAnimationFrame(frame);
    cancelAnimationFrame(focusFrame);
    cancelConflict?.();
  });

  function openContext(
    event: MouseEvent | KeyboardEvent,
    target: Target | null,
    searchResult = false,
  ) {
    event.preventDefault();
    if (!enabled()) return;
    const trigger =
      searchResult && event.currentTarget instanceof HTMLElement
        ? event.currentTarget
        : viewport;
    const row =
      !searchResult && target
        ? document.getElementById(rowId(target.path))
        : undefined;
    const rect = (row ?? trigger)?.getBoundingClientRect();
    const point =
      "clientX" in event && (event.clientX !== 0 || event.clientY !== 0)
        ? { x: event.clientX, y: event.clientY }
        : {
            x: rect?.left ?? 0,
            y: (row || searchResult ? rect?.bottom : rect?.top) ?? 0,
          };
    const next =
      target && !searchResult && selected().has(target.path)
        ? [...selected()]
        : target
          ? [target.path]
          : [];
    if (target && !searchResult && next.length === 1) select(target.path);
    setConfirmDelete(false);
    setContext({
      anchor: { ...point, trigger },
      target,
      paths: next,
      search: searchResult,
    });
    setContextOpen(true);
  }

  function clipboard(text: string) {
    perform(() => writeClipboardText(text), "Could not copy path");
  }

  function menuActions(menu: Context): MenuAction[] {
    const target = menu.target ?? { path: root(), directory: true };
    const { path, directory } = target;
    const actions: MenuAction[] = [];
    const item = (label: string, select: () => void, shortcut?: string) =>
      actions.push({ label, select, shortcut });
    const separator = (label: string) => {
      if (actions.length) actions.push({ label, kind: "separator" });
    };
    if (menu.paths.length <= 1) {
      if (!directory) item("Open", () => props.onOpenFile(path, !menu.search));
      if (directory && props.onRevealInTerminal)
        item("Open in Terminal", () => props.onRevealInTerminal?.(path));
      if (directory && props.onOpenInSourceControl)
        item("Open in Source Control", () =>
          props.onOpenInSourceControl?.(path),
        );
      if (directory && props.onOpenGitHistory)
        item("Open Git History", () => props.onOpenGitHistory?.(path));
      const revealPath = hostRevealPath(path, workspace);
      if (revealPath)
        item(revealLabel, () =>
          perform(() => revealItemInDir(revealPath), "Could not reveal path"),
        );
      if (!menu.search) {
        separator("File operations");
        const destination = directory ? path : parentDir(path, windows, root());
        item("New File", () => beginCreate(destination, false));
        item("New Folder", () => beginCreate(destination, true));
        if (menu.target) item("Rename", () => beginRename(path), "F2");
        item(
          "Paste",
          () => paste(menu.target ? destination : null),
          IS_MAC ? "⌘V" : "Ctrl+V",
        );
      }
      separator("Copy paths");
      item("Copy Path", () => clipboard(path));
      if (menu.target && !menu.search)
        item("Copy Relative Path", () =>
          perform(
            (id) =>
              writeClipboardText(commands.explorerRelativePath(id, path), {
                isCurrent: () => explorer.isCurrent(id),
              }),
            "Could not copy relative path",
          ),
        );
    }
    if (!menu.search && menu.paths.length)
      item(menu.paths.length > 1 ? "Copy Files" : "Copy File", () =>
        copyFiles(menu.paths),
      );
    if (menu.target && menu.paths.length <= 1 && props.onAttachToAgent) {
      separator("Ask Terax");
      item("Ask Terax About This", () => props.onAttachToAgent?.(path));
    }
    if (!menu.target) item("Refresh", refresh);
    if (!menu.search && menu.paths.length) {
      separator("Delete actions");
      const confirming = confirmDelete();
      actions.push({
        id: "delete",
        destructive: true,
        label: confirming
          ? "Click again to confirm"
          : menu.paths.length > 1
            ? `Delete ${menu.paths.length} items`
            : "Delete",
        keepOpen: !confirming,
        select() {
          if (!confirming) {
            setConfirmDelete(true);
            return;
          }
          perform(async (id) => {
            const result = await commands.explorerDelete(id, menu.paths);
            if (result.deleted.length)
              props.onPathsDeleted?.(result.deleted, workspace);
            if (result.failed && explorer.isCurrent(id))
              reportError(
                `Could not delete ${result.failed} item${result.failed === 1 ? "" : "s"}`,
              );
          }, "Delete failed");
        },
      });
    }
    return actions;
  }

  function onContextMenu(event: MouseEvent) {
    const path =
      event.target instanceof Element
        ? event.target.closest<HTMLElement>("[data-fs-path]")?.dataset.fsPath
        : undefined;
    openContext(event, path ? { path, directory: isDirectory(path) } : null);
  }

  function keyDown(event: KeyboardEvent) {
    if (
      !enabled() ||
      event.defaultPrevented ||
      event.isComposing ||
      edit() ||
      contextOpen() ||
      (event.target instanceof Element &&
        event.target.closest("input, textarea, [contenteditable=true]"))
    )
      return;
    const path = anchor();
    const key = event.key.toLowerCase();
    const model = tree();
    const index = path ? (model.entryIndices.get(path) ?? -1) : -1;
    const row = model.entries[index];
    if (
      isPrimaryModifierPressed(event) &&
      !(event.ctrlKey && event.metaKey) &&
      !event.altKey &&
      !event.shiftKey
    ) {
      if (key === "v") {
        event.preventDefault();
        paste(path ? destinationDir(path) : null);
      } else if (key === "c" && selected().size) {
        event.preventDefault();
        copyFiles([...selected()]);
      }
      return;
    }
    switch (event.key) {
      case "ContextMenu":
      case "F10":
        if (event.key === "F10" && !event.shiftKey) return;
        openContext(
          event,
          row ? { path: row.path, directory: isDirectory(row.path) } : null,
        );
        return;
      case "ArrowDown":
      case "ArrowUp":
      case "Home":
      case "End": {
        const count = model.entries.length;
        if (!count) return;
        const delta = event.key === "ArrowDown" ? 1 : -1;
        const next =
          event.key === "Home"
            ? 0
            : event.key === "End" || (index === -1 && delta === -1)
              ? count - 1
              : Math.max(0, Math.min(count - 1, index + delta));
        select(model.entries[next].path, true);
        break;
      }
      case "ArrowRight":
        if (!row || !isDirectory(row.path)) return;
        if (!expanded().has(row.path)) expand(row.path, true);
        else if (model.entries[index + 1]?.parent === row.path)
          select(model.entries[index + 1].path, true);
        break;
      case "ArrowLeft":
        if (!row) return;
        if (isDirectory(row.path) && expanded().has(row.path))
          expand(row.path, false);
        else if (row.parent !== root()) select(row.parent, true);
        break;
      case "Enter":
        if (!row) return;
        if (isDirectory(row.path)) expand(row.path, !expanded().has(row.path));
        else props.onOpenFile(row.path);
        break;
      case "F2": {
        if (
          event.ctrlKey ||
          event.altKey ||
          event.shiftKey ||
          event.metaKey ||
          event.repeat ||
          selected().size !== 1
        )
          return;
        const target = selected().values().next().value;
        if (!target || !model.entryIndices.has(target)) return;
        beginRename(target);
        break;
      }
      case "Escape":
        if (!row || selected().size < 2) return;
        select(row.path);
        break;
      default:
        return;
    }
    event.preventDefault();
  }

  function renderRow(row: Row) {
    const indentation = { "padding-left": `${6 + row.depth * 12}px` };
    if (row.kind === "status") {
      const opening = () =>
        row.path === root() ? errorText(explorer.openingError()) : "";
      const failed = () => row.state === "error" || !!opening();
      const message = () => opening() || row.message;
      return (
        <div
          class={[
            "flex h-6 items-center gap-2 pr-2 text-xs",
            failed() ? "text-destructive" : "text-muted-foreground",
          ]}
          style={{
            "padding-left": `${row.depth ? 28 + row.depth * 12 : 12}px`,
          }}
        >
          <span class="min-w-0 truncate" title={failed() ? message() : ""}>
            {message()}
          </span>
          <Show when={failed()}>
            <button
              type="button"
              class="shrink-0 rounded-sm font-medium text-foreground/80 outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50"
              onClick={() => {
                if (opening()) explorer.retry();
                else perform((id) => commands.explorerRefresh(id, row.path));
              }}
            >
              Retry
            </button>
          </Show>
        </div>
      );
    }
    const name = () =>
      row.kind === "entry" ? names(row.path) : row.directory ? "" : "untitled";
    const directory = () =>
      row.kind === "entry" ? isDirectory(row.path) : row.directory;
    const open = () => row.kind === "entry" && expanded().has(row.path);
    const editing = () =>
      row.kind === "create" ||
      (edit()?.kind === "rename" && edit()?.path === row.path);
    const chosen = () => selected().has(row.path);
    const decoration = () => {
      const value = node(row.path);
      return explorer.meta()?.preferences.gitDecorations &&
        row.kind === "entry" &&
        !row.gitignored &&
        value?.gitStatus
        ? gitText[value.gitStatus]
        : "";
    };

    const icon = () => (
      <Show
        when={directory()}
        fallback={<FileIcon name={name()} class="size-4 shrink-0" />}
      >
        <FolderIcon name={name()} expanded={open()} class="size-4 shrink-0" />
      </Show>
    );
    return (
      <Show
        when={editing()}
        fallback={
          <button
            type="button"
            role="treeitem"
            id={rowId(row.path)}
            aria-level={row.depth + 1}
            aria-selected={chosen() ? "true" : "false"}
            aria-expanded={
              directory() ? (open() ? "true" : "false") : undefined
            }
            tabindex={-1}
            data-fs-path={row.path}
            onClick={(event) => {
              if (drag.suppressClick() || edit()) return;
              focusTree();
              selectWithModifiers(row.path, event);
              if (event.shiftKey || isPrimaryModifierPressed(event)) return;
              if (directory()) expand(row.path, !open());
              else props.onOpenFile(row.path);
            }}
            onDblClick={() => {
              if (!directory() && selected().size === 1) beginRename(row.path);
            }}
            class={[
              "group flex h-6 w-full min-w-0 cursor-pointer items-center gap-2 rounded-sm px-1.5 text-left text-[13px] transition-colors hover:bg-accent/70",
              chosen()
                ? "bg-accent/60 text-foreground group-focus-within/tree:bg-accent"
                : explorer.meta()?.preferences.gitDecorations &&
                    row.kind === "entry" &&
                    row.gitignored
                  ? "text-muted-foreground/70"
                  : "text-foreground/85",
              drag.destination() === row.path &&
                "bg-primary/10 ring-1 ring-inset ring-primary/60",
            ]}
            style={indentation}
          >
            <span class="flex size-3.5 shrink-0 items-center justify-center text-muted-foreground">
              <Show when={directory()}>
                <Icon
                  icon={ArrowRight01Icon}
                  size={12}
                  strokeWidth={2.25}
                  class={["transition-transform", open() && "rotate-90"]}
                />
              </Show>
            </span>
            {icon()}
            <span
              class={["min-w-0 flex-1 truncate", !chosen() && decoration()]}
            >
              {name()}
            </span>
          </button>
        }
      >
        <div
          class="flex h-6 w-full min-w-0 items-center gap-2 px-1.5 text-[13px]"
          style={indentation}
        >
          <span class="size-3.5 shrink-0" />
          {icon()}
          <InlineName
            initial={row.kind === "entry" ? name() : ""}
            directory={directory()}
            placeholder={
              row.kind === "create"
                ? row.directory
                  ? "New folder"
                  : "New file"
                : undefined
            }
            onCommit={(next, restoreFocus) => finishEdit(next, restoreFocus)}
            onCancel={(restoreFocus) => finishEdit(undefined, restoreFocus)}
          />
        </div>
      </Show>
    );
  }

  return (
    <div ref={container} class="flex h-full flex-col outline-none">
      <div class="flex h-8 shrink-0 items-center gap-1 border-b border-border/60 px-2">
        <span
          class="flex min-w-0 flex-1 items-center text-xs font-medium text-foreground/80"
          title={root()}
        >
          <FolderIcon
            name={rootName(root(), windows)}
            height={15}
            width={15}
            class="mx-1.5 shrink-0"
          />
          <span class="truncate">{rootName(root(), windows)}</span>
        </span>
        <Button
          variant="ghost"
          size="icon"
          class={[
            "size-6 text-muted-foreground hover:text-foreground",
            search() && "bg-accent text-foreground",
          ]}
          title="Search files"
          aria-label="Search files"
          aria-pressed={search() ? "true" : "false"}
          onClick={() => {
            if (search()) closeSearch();
            else setSearch(true);
          }}
        >
          <Icon icon={Search01Icon} size={13} strokeWidth={2} />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          class="size-6 text-muted-foreground hover:text-foreground"
          title="New file"
          aria-label="New file"
          disabled={!enabled()}
          onClick={() => beginCreate(root(), false)}
        >
          <Icon icon={FileAddIcon} size={13} strokeWidth={2} />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          class="size-6 text-muted-foreground hover:text-foreground"
          title="New folder"
          aria-label="New folder"
          disabled={!enabled()}
          onClick={() => beginCreate(root(), true)}
        >
          <Icon icon={FolderAddIcon} size={13} strokeWidth={2} />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          class="size-6 text-muted-foreground hover:text-foreground"
          title="Refresh"
          aria-label="Refresh"
          onClick={refresh}
        >
          <Icon icon={Refresh01Icon} size={12} strokeWidth={2} />
        </Button>
      </div>
      <Show when={search()}>
        <ExplorerSearch
          root={root()}
          workspace={workspace}
          query={query()}
          setQuery={setQuery}
          enabled={enabled()}
          showHidden={props.preferences.showHidden}
          onClose={closeSearch}
          onOpenFile={(path) => props.onOpenFile(path)}
          onReveal={(path) => {
            closeSearch();
            revealExpansion = undefined;
            setReveal(keyPath(path));
          }}
          onMenu={(event, hit: SearchHit) =>
            openContext(event, { path: hit.path, directory: hit.is_dir }, true)
          }
        />
      </Show>
      <VirtualList
        items={tree().rows}
        getKey={rowKey}
        rowHeight={24}
        overscan={8}
        keepMountedKey={editKey()}
        role="tree"
        tabindex={0}
        onKeyDown={keyDown}
        onFocus={(event) => {
          // The keyboard needs a row to start from. A click brings its own.
          const first = tree().entries[0];
          if (
            event.target === viewport &&
            !viewport.matches(":active") &&
            !selected().size &&
            first
          )
            select(first.path, true);
        }}
        aria-label="Files"
        aria-multiselectable="true"
        aria-activedescendant={anchor() ? rowId(anchor() ?? "") : undefined}
        data-explorer-drop=""
        class={[
          "group/tree min-h-0 min-w-0 flex-1 overflow-x-hidden outline-none [scrollbar-gutter:stable]",
          search() && query().trim() && "hidden",
          drag.destination() === root() &&
            "rounded-sm ring-1 ring-inset ring-primary/50",
        ]}
        elementRef={(element) => {
          viewport = element;
        }}
        listRef={(handle) => {
          list = handle;
        }}
        onPointerDown={drag.pointerDown}
        onContextMenu={onContextMenu}
      >
        {renderRow}
      </VirtualList>
      <MenuPopup
        anchor={contextOpen() ? context()?.anchor : undefined}
        class="[--menu-content-min-width:11rem] rounded-2xl p-1"
        onClose={() => setContextOpen(false)}
        onExit={() => setContext(undefined)}
      >
        {() => (
          <MenuActions
            actions={() => {
              const menu = context();
              return menu ? menuActions(menu) : [];
            }}
            itemClass="rounded-xl px-2.5 py-1.5 text-xs gap-2"
          />
        )}
      </MenuPopup>
      <Show when={drag.label()}>
        <div
          ref={drag.ghostRef}
          class="pointer-events-none fixed top-0 left-0 z-50 flex items-center gap-1.5 rounded-sm border border-border/70 bg-card/95 px-2 py-1 text-[12px] text-foreground shadow-md"
        >
          {drag.label()}
        </div>
      </Show>
    </div>
  );
}
