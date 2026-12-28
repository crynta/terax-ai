import {
  VirtualList,
  type VirtualListHandle,
} from "@/ui/virtual-list/VirtualList";
import {
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import type { View } from "./createReview";
import type { ReviewComment, Side } from "./lib/comments";
import {
  type Closed,
  type Folder,
  folderOf,
  type ReviewFile,
} from "./lib/files";
import type { Spot } from "./lib/follow";
import {
  buildRows,
  type Draft,
  firstChange,
  type Hunk,
  indent,
  type HunkRow,
  type LineRow,
  type Patch,
  type Row,
  shownLength,
} from "./lib/rows";
import {
  Below,
  CommentBox,
  CommentCard,
  DiffLine,
  FileHead,
  FolderHead,
  HunkHead,
  Picture,
} from "./ReviewRows";

const nameOf = (path: string) =>
  path.split(/[\\/]/).filter(Boolean).at(-1) ?? "";

const HEAD = 34;
const LINE = 20;
/** A pointer that does not move for this long is not in use. */
const RESTING_MS = 3_000;

export type ListHandle = {
  focus(): void;
  bring(spot: Spot): void;
  bringComment(id: string): void;
  /** Runs a key of the card. Says whether it meant something. */
  key(key: string): boolean;
  /** Someone points at, selects or comments on something, so it stays put. */
  held(): boolean;
};

type Picked = { path: string; side: Side; from: number; to: number };

export function ReviewList(props: {
  view: Pick<View, "key" | "spacing" | "patches"> & { page: { root: string } };
  /** Only to read: nothing to comment on, to undo or to open. */
  reading?: boolean;
  folders: readonly Folder[];
  folded(folder: Folder): boolean;
  patch(file: ReviewFile): Patch | undefined;
  ended(file: ReviewFile): boolean;
  fresh: ReadonlySet<string>;
  comments: readonly ReviewComment[];
  viewed(file: ReviewFile): boolean;
  closed(file: ReviewFile): { closed: boolean; why?: Closed };
  canUndo(file: ReviewFile): boolean;
  handle(handle: ListHandle): void;
  onTouch(): void;
  onLeave(): void;
  onFold(file: ReviewFile, closed: boolean): void;
  onFoldFolder(folder: Folder, closed: boolean): void;
  /** Reads unchanged lines above a change, or below the last one. */
  onUnfold(file: ReviewFile, at: number, above?: number): void;
  onViewed(file: ReviewFile): void;
  onOpen(file: ReviewFile, line?: number): void;
  onUndo(file: ReviewFile, hunk?: Hunk): void;
  onComment(draft: Draft, text: string): void;
  onEditComment(id: string, text: string | null): void;
}) {
  const [draft, setDraft] = createSignal<Draft>();
  const [cursor, setCursor] = createSignal<string>();
  const [pick, setPick] = createSignal<Picked>();
  const [top, setTop] = createSignal(0);
  const [columns, setColumns] = createSignal(60);
  let list: VirtualListHandle | undefined;
  let scroller!: HTMLDivElement;
  /** When the pointer last moved over the changes, 0 when it is elsewhere. */
  let pointer = 0;
  let bringing = 0;

  const rows = createMemo(() =>
    buildRows({
      folders: props.folders,
      folded: props.folded,
      closed: props.closed,
      patch: props.patch,
      ended: props.ended,
      spacing: props.view.spacing,
      comments: props.comments,
      draft: draft(),
    }),
  );
  const isHead = (row: Row) => row.kind === "file" || row.kind === "folder";
  const isStop = (row: Row) =>
    row.kind === "hunk" ||
    row.kind === "picture" ||
    row.kind === "note" ||
    (isHead(row) && row.closed);
  const cursorAt = createMemo(() => {
    const key = cursor();
    return key === undefined ? -1 : rows().findIndex((row) => row.key === key);
  });
  const cursorRow = () => rows()[cursorAt()];
  const cursorHunk = () => {
    const row = cursorRow();
    return row?.kind === "hunk" ? row.hunk : undefined;
  };

  const rowHeight = (row: Row) => {
    switch (row.kind) {
      case "file":
        return HEAD;
      case "folder":
        return 30;
      case "hunk":
      case "below":
        return 26;
      case "line": {
        const { text } = row.hunk.lines[row.index];
        const inset = Math.min(indent(text), columns() / 2);
        const rest = (shownLength(text) - inset) / (columns() - inset);
        return LINE * Math.max(1, Math.ceil(rest));
      }
      case "waiting":
        return Math.min(600, LINE * (row.file.added + row.file.removed + 6));
      case "picture":
        return 180;
      case "comment":
        return 44;
      case "draft":
        return 100;
      case "end":
        return 10;
      default:
        return 34;
    }
  };

  const element = (index: number) =>
    scroller.querySelector<HTMLElement>(`[data-virtual-row-index="${index}"]`);

  /** Where a row is inside the view, if it is there at all. */
  function place(index: number) {
    const box = element(index)?.getBoundingClientRect();
    if (!box) return;
    const frame = scroller.getBoundingClientRect();
    return { top: box.top - frame.top, bottom: box.bottom - frame.top };
  }

  function readTop() {
    const frame = scroller.getBoundingClientRect();
    let first = Number.POSITIVE_INFINITY;
    for (const row of scroller.querySelectorAll<HTMLElement>(
      "[data-virtual-row-index]",
    )) {
      const index = Number(row.dataset.virtualRowIndex);
      if (index < first && row.getBoundingClientRect().bottom > frame.top + 1)
        first = index;
    }
    if (Number.isFinite(first)) setTop(first);
  }

  /** Moves only when it must, and leaves a little of what came before. */
  function bring(index: number) {
    if (index < 0) return;
    const at = place(index);
    const height = scroller.clientHeight;
    if (at && at.top >= HEAD && at.top <= height * 0.7) return;
    const all = untrack(rows);
    // A row above the wanted one, so its context stays in sight.
    let first = index;
    let above = /^(folder|file)$/.test(all[index].kind)
      ? 0
      : HEAD + height * 0.1;
    while (first > 0 && above > 0) above -= rowHeight(all[--first]);
    list?.scrollToIndex(first, { align: "start" });
    readTop();
  }

  const topFile = createMemo(() => rows()[Math.min(top(), rows().length - 1)]);
  /** The name of a long file stays in sight. */
  const pinned = createMemo(() => {
    const row = topFile();
    return row && !/^(folder|file|end)$/.test(row.kind) ? row.file : undefined;
  });

  function step(by: 1 | -1, wanted: (row: Row) => boolean) {
    const all = rows();
    const at = cursorAt();
    const seen = at >= 0 ? place(at) : undefined;
    const inView = seen && seen.bottom > 0 && seen.top < scroller.clientHeight;
    let index = inView ? at : by > 0 ? top() - 1 : top() + 1;
    do index += by;
    while (index >= 0 && index < all.length && !wanted(all[index]));
    const row = all[index];
    if (!row) return;
    setCursor(row.key);
    bring(index);
  }

  /** From a change to its file, and from a file to its folder. */
  function rise(to: "file" | "folder") {
    const all = rows();
    let index = cursorAt();
    while (index >= 0 && all[index].kind !== to) index--;
    if (index < 0) return;
    setCursor(all[index].key);
    bring(index);
  }

  const unfold = (row: HunkRow) =>
    props.onUnfold(
      row.file,
      Number(row.key.slice(row.key.lastIndexOf("\0") + 1)),
      row.above,
    );
  /** One change alone needs a text file that both sides know. */
  const canUndo = (file: ReviewFile, hunk?: Hunk) =>
    props.canUndo(file) &&
    (!hunk ||
      (file.status === "modified" &&
        !file.symlink &&
        props.view.spacing &&
        !props.view.patches.get(file.path)?.truncated));

  const fileHere = () => {
    const row = cursorRow();
    const seen = row && place(cursorAt());
    if (row && seen && seen.bottom > 0 && seen.top < scroller.clientHeight)
      return row.kind === "folder" ? undefined : row.file;
    return topFile()?.file;
  };

  function selected(): Draft | undefined {
    const selection = window.getSelection();
    if (!selection || selection.isCollapsed) return;
    const ends = [selection.anchorNode, selection.focusNode].map((node) => {
      const parent = node instanceof Element ? node : node?.parentElement;
      const row = parent?.closest<HTMLElement>("[data-virtual-row-index]");
      return scroller.contains(row ?? null)
        ? Number(row?.dataset.virtualRowIndex)
        : -1;
    });
    const [from, to] = ends.sort((a, b) => a - b);
    const lines = rows()
      .slice(from, to + 1)
      .filter((row): row is LineRow => row.kind === "line");
    const { file } = lines[0] ?? {};
    if (from < 0 || !file) return;
    const of = lines.filter((row) => row.file === file);
    return draftFor(
      file.path,
      of.map((row) => row.hunk.lines[row.index]),
    );
  }

  function draftFor(
    path: string,
    lines: readonly Hunk["lines"][number][],
  ): Draft | undefined {
    const news = lines.flatMap((l) => (l.newLine === null ? [] : [l.newLine]));
    const olds = lines.flatMap((l) => (l.oldLine === null ? [] : [l.oldLine]));
    const [side, numbers] = news.length
      ? (["new", news] as const)
      : (["old", olds] as const);
    if (!numbers.length) return;
    return { path, side, start: numbers[0], end: numbers[numbers.length - 1] };
  }

  function commentOnHunk(file: ReviewFile, hunk: Hunk) {
    const changed = hunk.lines.filter((line) => line.kind !== "context");
    write(
      draftFor(
        file.path,
        changed.some((l) => l.kind === "add")
          ? changed.filter((l) => l.kind === "add")
          : changed,
      ),
    );
  }

  function write(next: Draft | undefined) {
    if (!next) return;
    props.onTouch();
    setDraft(next);
    requestAnimationFrame(() => {
      const index = untrack(rows).findIndex((row) => row.kind === "draft");
      bring(index);
    });
  }

  function key(name: string) {
    const file = fileHere();
    switch (name) {
      case "j":
      case "k":
        step(name === "j" ? 1 : -1, isStop);
        return true;
      case "]":
      case "[":
        step(
          name === "]" ? 1 : -1,
          (row) => isHead(row) && (row.kind === "file" || row.closed),
        );
        return true;
      case "v":
        if (!file) return true;
        if (!props.viewed(file)) {
          const all = rows();
          const at = all.findIndex(
            (row) => row.kind === "file" && row.file === file,
          );
          const next = all.find(
            (row, index) =>
              index > at && row.kind === "file" && !props.viewed(row.file),
          );
          setCursor(next?.key ?? all[at]?.key);
        }
        props.onViewed(file);
        requestAnimationFrame(() => bring(cursorAt()));
        return true;
      case "o": {
        if (props.reading) return false;
        const hunk = cursorHunk();
        if (file)
          props.onOpen(
            file,
            hunk && cursorRow()?.file === file ? firstChange(hunk) : undefined,
          );
        return true;
      }
      case "c": {
        if (props.reading) return false;
        const text = selected();
        if (text) write(text);
        else {
          let row = cursorRow();
          if (row?.kind !== "hunk" || row.file !== file)
            row = rows()
              .slice(top())
              .find((row) => row.kind === "hunk") as Row;
          if (row?.kind === "hunk") commentOnHunk(row.file, row.hunk);
        }
        return true;
      }
      case "u": {
        const row = cursorRow();
        const hunk = cursorHunk();
        if (
          file &&
          row?.kind !== "folder" &&
          row?.file === file &&
          canUndo(file, hunk)
        )
          props.onUndo(file, hunk);
        return true;
      }
      case "Enter":
      case "ArrowLeft":
      case "ArrowRight": {
        const row = cursorRow();
        if (!row) return false;
        if (!isHead(row)) {
          if (name === "ArrowLeft") rise("file");
          if (name === "ArrowRight" && row.kind === "hunk" && row.above)
            unfold(row);
          return name !== "Enter";
        }
        const close = name === "Enter" ? !row.closed : name === "ArrowLeft";
        if (close === row.closed) {
          if (close) rise("folder");
        } else if (row.kind === "file") props.onFold(row.file, close);
        else props.onFoldFolder(row.folder, close);
        return true;
      }
    }
    return false;
  }

  function startPick(row: LineRow, event: PointerEvent) {
    if (event.button !== 0) return;
    event.preventDefault();
    (event.currentTarget as HTMLElement).releasePointerCapture?.(
      event.pointerId,
    );
    const line = row.hunk.lines[row.index];
    const side: Side = line.kind === "remove" ? "old" : "new";
    const at = side === "old" ? line.oldLine : line.newLine;
    if (at === null) return;
    const before = draft();
    const from =
      event.shiftKey && before?.path === row.file.path && before.side === side
        ? before.start
        : at;
    setPick({ path: row.file.path, side, from, to: at });
    const finish = (up: PointerEvent) => {
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", finish);
      const done = pick();
      setPick(undefined);
      if (!done || up.type === "pointercancel") return;
      write({
        path: done.path,
        side: done.side,
        start: Math.min(done.from, done.to),
        end: Math.max(done.from, done.to),
      });
    };
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", finish);
  }
  const reach = (row: LineRow) => {
    const current = pick();
    if (!current || current.path !== row.file.path) return;
    const line = row.hunk.lines[row.index];
    const at = current.side === "old" ? line.oldLine : line.newLine;
    if (at !== null && (current.side === "new" || line.kind === "remove"))
      setPick({ ...current, to: at });
  };
  const picked = (row: LineRow) => {
    const range = pick() ?? draft();
    if (!range || range.path !== row.file.path) return false;
    const line = row.hunk.lines[row.index];
    const at = range.side === "old" ? line.oldLine : line.newLine;
    if (at === null || (range.side === "old") !== (line.kind === "remove"))
      return false;
    const [a, b] =
      "from" in range ? [range.from, range.to] : [range.start, range.end];
    return at >= Math.min(a, b) && at <= Math.max(a, b);
  };

  const isFresh = (file: ReviewFile, hunk: Hunk) =>
    props.fresh.has(`${file.path}\0${hunk.id}`);

  // A place in one scope means nothing in another.
  const shown = createMemo(() => props.view.key);
  createEffect(
    shown,
    () => {
      setDraft(undefined);
      setCursor(undefined);
      setTop(0);
      list?.scrollToIndex(0, { align: "start" });
    },
    { defer: true },
  );

  onSettled(() => {
    props.handle({
      focus: () => scroller.focus({ preventScroll: true }),
      bring(spot) {
        // The list knows its new rows only after this change is on screen.
        cancelAnimationFrame(bringing);
        bringing = requestAnimationFrame(() => {
          const all = untrack(rows);
          const hunk = all.findIndex(
            (row) =>
              row.kind === "hunk" &&
              row.file.path === spot.path &&
              row.hunk.id === spot.hunk,
          );
          if (hunk >= 0) setCursor(all[hunk].key);
          bring(
            hunk >= 0
              ? hunk
              : Math.max(
                  all.findIndex(
                    (row) => row.kind === "file" && row.file.path === spot.path,
                  ),
                  all.findIndex(
                    (row) =>
                      row.kind === "folder" &&
                      row.closed &&
                      row.folder.files.some((file) => file.path === spot.path),
                  ),
                ),
          );
        });
      },
      bringComment: (id) =>
        bring(untrack(rows).findIndex((row) => row.key === `c\0${id}`)),
      key,
      held: () =>
        (pointer > 0 && performance.now() - pointer < RESTING_MS) ||
        !!untrack(draft) ||
        !!untrack(selected),
    });
    const measure = document.createElement("canvas").getContext("2d");
    const read = () => {
      const code = getComputedStyle(scroller);
      let width = 7.2;
      if (measure) {
        measure.font = `${code.getPropertyValue("--rv-size") || "12px"} ${code.getPropertyValue("--rv-font") || "monospace"}`;
        width = measure.measureText("0".repeat(40)).width / 40 || width;
      }
      // WebKit takes `ch` from the wrong font here.
      scroller.style.setProperty("--rv-ch", `${width}px`);
      setColumns(Math.max(20, Math.floor((scroller.clientWidth - 70) / width)));
    };
    const observer = new ResizeObserver(read);
    observer.observe(scroller);
    let frame = 0;
    const scrolled = () => {
      frame ||= requestAnimationFrame(() => {
        frame = 0;
        readTop();
      });
    };
    scroller.addEventListener("scroll", scrolled, { passive: true });
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
      cancelAnimationFrame(bringing);
      scroller.removeEventListener("scroll", scrolled);
    };
  });
  createEffect(rows, () => {
    const frame = requestAnimationFrame(readTop);
    return () => cancelAnimationFrame(frame);
  });
  onCleanup(() => setPick(undefined));

  const head = (file: ReviewFile, folder: string, key?: string) => {
    const state = () => props.closed(file);
    return (
      <FileHead
        file={file}
        folder={folder}
        closed={state().closed}
        why={state().why}
        viewed={props.viewed(file)}
        current={key !== undefined && cursor() === key}
        canUndo={props.canUndo(file)}
        onFold={() => {
          const closing = !state().closed;
          props.onFold(file, closing);
          // Folding a file from its pinned name must not lose the place.
          if (closing)
            requestAnimationFrame(() =>
              bring(
                untrack(rows).findIndex(
                  (row) => row.kind === "file" && row.file === file,
                ),
              ),
            );
        }}
        onViewed={() => props.onViewed(file)}
        onOpen={props.reading ? undefined : () => props.onOpen(file)}
        onUndo={() => props.onUndo(file)}
      />
    );
  };

  return (
    <div
      class="rv-frame"
      onPointerMove={() => {
        pointer = performance.now();
      }}
      onPointerLeave={() => {
        pointer = 0;
        props.onLeave();
      }}
    >
      <Show when={pinned()} keyed>
        {(file) => (
          <div class="rv-pinned">{head(file, folderOf(file.path))}</div>
        )}
      </Show>
      <VirtualList
        class="rv-list"
        role="region"
        aria-label="Changed files"
        tabindex={0}
        items={rows()}
        getKey={(row) => row.key}
        rowHeight={rowHeight}
        measure
        overscan={12}
        keepMountedKey={draft() ? "draft" : undefined}
        elementRef={(node) => {
          scroller = node;
        }}
        listRef={(handle) => {
          list = handle;
        }}
        onWheel={() => props.onTouch()}
        onPointerDown={() => props.onTouch()}
        onFocus={() => {
          // Whoever comes with the keyboard sees where they are.
          if (cursorAt() < 0 && scroller.matches(":focus-visible"))
            step(1, (row) => isHead(row) || isStop(row));
        }}
      >
        {(row) => {
          switch (row.kind) {
            case "folder":
              return (
                <FolderHead
                  folder={row.folder}
                  top={nameOf(props.view.page.root)}
                  closed={row.closed}
                  current={cursor() === row.key}
                  onFold={() => props.onFoldFolder(row.folder, !row.closed)}
                />
              );
            case "file":
              return head(row.file, row.within, row.key);
            case "below":
              return <Below onUnfold={() => props.onUnfold(row.file, -1)} />;
            case "hunk":
              return (
                <HunkHead
                  hunk={row.hunk}
                  above={props.reading ? 0 : row.above}
                  onUnfold={() => unfold(row)}
                  current={cursor() === row.key}
                  fresh={isFresh(row.file, row.hunk)}
                  canUndo={canUndo(row.file, row.hunk)}
                  onUndo={() => props.onUndo(row.file, row.hunk)}
                  onComment={
                    props.reading
                      ? undefined
                      : () => commentOnHunk(row.file, row.hunk)
                  }
                />
              );
            case "line":
              return (
                <DiffLine
                  row={row}
                  current={cursorHunk() === row.hunk}
                  fresh={isFresh(row.file, row.hunk)}
                  picked={picked(row)}
                  onPick={
                    props.reading ? undefined : (event) => startPick(row, event)
                  }
                  onReach={() => reach(row)}
                />
              );
            case "note":
              return <p class="rv-note">{row.text}</p>;
            case "waiting":
              return <div class="rv-waiting" />;
            case "picture":
              return props.reading ? (
                <p class="rv-note">Not a text file.</p>
              ) : (
                <Picture root={props.view.page.root} file={row.file} />
              );
            case "comment":
              return (
                <CommentCard
                  comment={row.comment}
                  onEdit={(text) => props.onEditComment(row.comment.id, text)}
                  onRemove={() => props.onEditComment(row.comment.id, null)}
                />
              );
            case "draft":
              return (
                <Show when={draft()} keyed>
                  {(at) => (
                    <div class="rv-comment">
                      <CommentBox
                        label={
                          at.start === at.end
                            ? `Comment on line ${at.start}`
                            : `Comment on lines ${at.start} to ${at.end}`
                        }
                        draftKey={`${props.view.page.root} ${at.path} ${at.side} ${at.start} ${at.end}`}
                        action="Add comment"
                        onDone={(text) => {
                          props.onComment(at, text);
                          setDraft(undefined);
                          scroller.focus({ preventScroll: true });
                        }}
                        onCancel={() => {
                          setDraft(undefined);
                          scroller.focus({ preventScroll: true });
                        }}
                      />
                    </div>
                  )}
                </Show>
              );
            default:
              return <div class="rv-end" />;
          }
        }}
      </VirtualList>
    </div>
  );
}
