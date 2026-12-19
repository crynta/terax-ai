import type { JSX } from "@solidjs/web";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  omit,
  onSettled,
  untrack,
} from "solid-js";

type RowKey = string | number;
type Row = { key: RowKey; index: number; start: number; size: number };

function rowAt(rows: readonly Row[], offset: number): number {
  let low = 0;
  let high = rows.length;
  while (low < high) {
    const middle = (low + high) >>> 1;
    const row = rows[middle];
    if (row.start + row.size <= offset) low = middle + 1;
    else high = middle;
  }
  return low;
}

type Alignment = "auto" | "start" | "center" | "end";

export type VirtualListHandle = {
  scrollToIndex(index: number, options?: { align?: Alignment }): void;
};

type Props<T> = Omit<
  JSX.HTMLAttributes<HTMLDivElement>,
  "children" | "ref" | "style"
> & {
  style?: JSX.CSSProperties;
  items: readonly T[];
  getKey: (item: T, index: number) => RowKey;
  rowHeight: number | ((item: T, index: number) => number);
  measure?: boolean;
  overscan?: number;
  /** Rows to keep mounted outside the window, such as a focused input. */
  keepMounted?: (item: T, index: number) => boolean;
  before?: JSX.Element;
  children: (item: T, index: number) => JSX.Element;
  elementRef?: (element: HTMLDivElement) => void;
  listRef?: (handle: VirtualListHandle) => void;
};

export function VirtualList<T>(props: Props<T>) {
  const rest = omit(
    props,
    "items",
    "getKey",
    "rowHeight",
    "measure",
    "overscan",
    "keepMounted",
    "before",
    "children",
    "elementRef",
    "listRef",
  );
  let viewport!: HTMLDivElement;
  let before!: HTMLDivElement;
  let observer: ResizeObserver | undefined;
  const observed = new Map<Element, RowKey>();
  const measured = new Map<RowKey, number>();
  const [measurement, setMeasurement] = createSignal(0);
  const [scroll, setScroll] = createSignal<{
    top: number;
    key?: RowKey;
    within?: number;
  }>({ top: 0 });
  const [height, setHeight] = createSignal(0);
  const [margin, setMargin] = createSignal(0);

  const layout = createMemo(() => {
    measurement();
    const byKey = new Map<RowKey, Row>();
    let total = 0;
    const rows = props.items.map((item, index) => {
      const key = props.getKey(item, index);
      const estimate =
        typeof props.rowHeight === "number"
          ? props.rowHeight
          : props.rowHeight(item, index);
      const size = (props.measure ? measured.get(key) : undefined) ?? estimate;
      const row = { key, index, size, start: total };
      total += size;
      byKey.set(key, row);
      return row;
    });
    return { byKey, rows, total };
  });

  let committedLayout: ReturnType<typeof layout>;
  let committedMargin = 0;

  const maxOffset = () => Math.max(0, layout().total + margin() - height());
  const clampOffset = (top: number) => Math.min(maxOffset(), Math.max(0, top));

  // Keep the visible key and intra-row offset when changes move the row.
  const offset = createMemo(() => {
    const { top, key, within = 0 } = scroll();
    const row = key === undefined ? undefined : layout().byKey.get(key);
    return clampOffset(
      row ? margin() + row.start + Math.min(within, row.size) : top,
    );
  });

  function scrollTo(top: number) {
    viewport.scrollTop = clampOffset(top);
    readScroll();
  }

  const handle: VirtualListHandle = {
    scrollToIndex(index, { align = "auto" } = {}) {
      const row = layout().rows[index];
      if (!row || !viewport) return;
      const start = row.start + margin();
      const end = start + row.size;
      const current = viewport.scrollTop;
      if (align === "auto") {
        if (start >= current && end <= current + height()) return;
        align = start < current ? "start" : "end";
      }
      if (align === "center") scrollTo(start - (height() - row.size) / 2);
      else scrollTo(align === "start" ? start : end - height());
    },
  };

  // The rows kept alive stay out of the scroll path: this only recomputes when
  // the items, their measurements, or the caller's predicate inputs change.
  const kept = createMemo<Row[]>(() => {
    const keep = props.keepMounted;
    if (!keep) return [];
    return layout().rows.filter((row) =>
      keep(props.items[row.index], row.index),
    );
  });

  const visible = createMemo(() => {
    const { rows } = layout();
    const viewportHeight = height();
    if (viewportHeight <= 0) return [];
    const padding = Math.max(0, Math.floor(props.overscan ?? 8));
    const top = offset() - margin();
    const bottom = top + viewportHeight;
    const end = rowAt(rows, bottom);
    const partiallyVisible = rows[end]?.start < bottom ? 1 : 0;
    const windowed = rows.slice(
      Math.max(0, rowAt(rows, top) - padding),
      end + partiallyVisible + padding,
    );
    const pinned = kept();
    if (!pinned.length) return windowed;
    const mounted = new Set(windowed.map((row) => row.key));
    return [...windowed, ...pinned.filter((row) => !mounted.has(row.key))].sort(
      (a, b) => a.index - b.index,
    );
  });

  function readScroll() {
    const top = viewport.scrollTop;
    const withinList = top - committedMargin;
    const rows = committedLayout?.rows;
    const row =
      rows && withinList > 0 ? rows[rowAt(rows, withinList)] : undefined;
    setScroll(
      row ? { top, key: row.key, within: withinList - row.start } : { top },
    );
  }

  function readViewport() {
    setHeight(viewport.clientHeight);
    setMargin(before.offsetHeight);
  }

  onSettled(() => {
    readViewport();
    readScroll();
    viewport.addEventListener("scroll", readScroll, { passive: true });
    let frame: number | undefined;
    let viewportChanged = false;
    let rowsChanged = false;
    observer = new ResizeObserver((entries) => {
      const byKey = committedLayout?.byKey;
      for (const entry of entries) {
        if (entry.target === viewport || entry.target === before) {
          viewportChanged = true;
          continue;
        }
        const key = observed.get(entry.target);
        const row = key === undefined ? undefined : byKey?.get(key);
        if (key === undefined || !row) continue;
        const size =
          entry.borderBoxSize?.[0]?.blockSize ??
          entry.target.getBoundingClientRect().height;
        if (size <= 0 || size === measured.get(key)) continue;
        measured.set(key, size);
        rowsChanged ||= size !== row.size;
      }
      if (frame === undefined && (viewportChanged || rowsChanged)) {
        // Publishing during observer delivery can mount rows at the same depth.
        frame = requestAnimationFrame(() => {
          frame = undefined;
          if (viewportChanged) readViewport();
          if (rowsChanged) setMeasurement((value) => value + 1);
          viewportChanged = false;
          rowsChanged = false;
        });
      }
    });
    observer.observe(viewport);
    observer.observe(before);
    for (const element of observed.keys())
      observer.observe(element, { box: "border-box" });
    props.listRef?.(handle);
    return () => {
      viewport.removeEventListener("scroll", readScroll);
      if (frame !== undefined) cancelAnimationFrame(frame);
      observer?.disconnect();
      observer = undefined;
    };
  });

  createEffect(
    () => layout(),
    (next) => {
      committedLayout = next;
      for (const key of measured.keys()) {
        if (!next.byKey.has(key)) measured.delete(key);
      }
    },
  );
  createEffect(
    () => [offset(), margin()] as const,
    ([top, nextMargin]) => {
      committedMargin = nextMargin;
      if (Math.abs(viewport.scrollTop - top) > 0.5) viewport.scrollTop = top;
    },
  );

  function Item(itemProps: { row: Row }) {
    let element!: HTMLDivElement;
    const key = untrack(() => itemProps.row.key);
    createEffect(
      () => props.measure,
      (measure) => {
        if (!measure) return;
        observed.set(element, key);
        observer?.observe(element, { box: "border-box" });
        return () => {
          observer?.unobserve(element);
          observed.delete(element);
        };
      },
    );
    // The row content remains owned by its key when rows move.
    return (
      <div
        ref={(node) => {
          element = node;
        }}
        data-virtual-row-index={itemProps.row.index}
        style={{
          position: "absolute",
          top: "0",
          left: "0",
          width: "100%",
          height: props.measure ? undefined : `${itemProps.row.size}px`,
          transform: `translateY(${itemProps.row.start}px)`,
        }}
      >
        {props.children(props.items[itemProps.row.index], itemProps.row.index)}
      </div>
    );
  }

  return (
    <div
      {...rest}
      ref={(element) => {
        viewport = element;
        props.elementRef?.(element);
      }}
      style={{
        "overflow-y": "auto",
        "overflow-anchor": "none",
        ...props.style,
      }}
    >
      <div
        ref={(node) => {
          before = node;
        }}
      >
        {props.before}
      </div>
      <div
        style={{
          height: `${layout().total}px`,
          position: "relative",
          width: "100%",
        }}
      >
        <For each={visible()} keyed={(row) => row.key}>
          {(row) => <Item row={row()} />}
        </For>
      </div>
    </div>
  );
}
