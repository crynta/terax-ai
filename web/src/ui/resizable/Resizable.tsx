import { cn } from "@/core/utils";
import type { JSX } from "@solidjs/web";
import {
  createContext,
  createEffect,
  createMemo,
  createSignal,
  createUniqueId,
  omit,
  onCleanup,
  onSettled,
  untrack,
  useContext,
} from "solid-js";
import {
  EPSILON,
  type Limits,
  normalize,
  type PanelLength,
  percentage,
  resizeDivider,
  transfer,
} from "./layout";

type Orientation = "horizontal" | "vertical";
type Layout = Record<string, number>;
type Size = { asPercentage: number; inPixels: number };
type DivProps = Omit<JSX.HTMLAttributes<HTMLDivElement>, "ref" | "style"> & {
  style?: JSX.CSSProperties;
  elementRef?: (element: HTMLDivElement) => void;
};

type GroupProps = DivProps & {
  orientation?: Orientation;
  defaultLayout?: Layout;
  layout?: Layout;
  onLayoutChange?: (layout: Layout) => void;
  onLayoutChanged?: (
    layout: Layout,
    meta: { isUserInteraction: boolean },
  ) => void;
};

export type ResizablePanelHandle = {
  collapse(): void;
  expand(): void;
  getSize(): Size;
  isCollapsed(): boolean;
  resize(size: PanelLength): void;
};

type PanelProps = Omit<DivProps, "onResize"> & {
  defaultSize?: PanelLength;
  minSize?: PanelLength;
  maxSize?: PanelLength;
  collapsible?: boolean;
  collapsedSize?: PanelLength;
  onResize?: (size: Size, id: string, previous?: Size) => void;
  panelRef?: (handle: ResizablePanelHandle) => void;
};

type HandleProps = DivProps & {
  withHandle?: boolean;
  disabled?: boolean;
  disableDoubleClick?: boolean;
  onDragging?: (active: boolean) => void;
};

type Panel = { id: string; element: HTMLDivElement; props: PanelProps };

const Group = createContext<{
  orientation: () => Orientation;
  layout: () => Layout;
  panels: () => readonly Panel[];
  limits(panel: Panel): Limits;
  scheduleMeasure(): void;
  register(panel: Panel): () => void;
  panelHandle(panel: Panel): ResizablePanelHandle;
  split(handle: HTMLDivElement): number;
  dividerDelta(
    split: number,
    delta: number,
    original?: readonly number[],
  ): void;
  resetDivider(split: number): void;
  toggleDivider(split: number): void;
  startDrag(finish: () => void): readonly number[] | undefined;
  finishDrag(original: readonly number[]): void;
  pointerScale(): number;
}>();

function useGroup() {
  const group = useContext(Group);
  if (!group)
    throw new Error("Resizable panels and handles require a panel group");
  return group;
}

export function ResizablePanelGroup(props: GroupProps) {
  const rest = omit(
    props,
    "orientation",
    "defaultLayout",
    "layout",
    "onLayoutChange",
    "onLayoutChanged",
    "elementRef",
  );
  const orientation = () => props.orientation ?? "horizontal";
  const [layout, setLayout] = createSignal<Layout>({});
  const [panels, setPanels] = createSignal<readonly Panel[]>([]);
  const registered = new Map<Element, Panel>();
  const recentLayouts = new Map<string, readonly number[]>();
  const previousSizes = new Map<string, Size>();
  const expanded = new Map<string, number>();
  let element!: HTMLDivElement;
  let pixels = 0;
  let measuredOrientation: Orientation;
  let topologyKey = "";
  let ordered: Panel[] = [];
  let orderedIds: string[] = [];
  let current: readonly number[] = [];
  let originalDrag: readonly number[] | undefined;
  let appliedLayout: Layout | undefined;
  let finishActiveDrag: (() => void) | undefined;
  const notifications: (() => void)[] = [];
  let notifying = false;
  let measureScheduled = false;

  function notify(batch: () => void) {
    notifications.push(batch);
    if (notifying) return;
    notifying = true;
    try {
      for (const publish of notifications) publish();
    } finally {
      notifications.length = 0;
      notifying = false;
    }
  }

  function limits(panel: Panel): Limits {
    const min = Math.min(
      100,
      Math.max(0, percentage(panel.props.minSize ?? "0%", pixels)),
    );
    return {
      min,
      max: Math.min(
        100,
        Math.max(min, percentage(panel.props.maxSize ?? "100%", pixels)),
      ),
      collapsed: panel.props.collapsible
        ? Math.min(
            min,
            Math.max(0, percentage(panel.props.collapsedSize ?? 0, pixels)),
          )
        : undefined,
    };
  }

  function snapshot() {
    return Object.fromEntries(
      orderedIds.map((id, index) => [id, current[index]]),
    );
  }

  function report(
    next: readonly number[],
    isUserInteraction: boolean,
    remeasure = false,
  ) {
    const changed =
      next.some(
        (size, index) => Math.abs(size - (current[index] ?? -1)) >= EPSILON,
      ) || next.length !== current.length;
    if (!changed && !remeasure) return;
    current = next;
    const values = snapshot();
    setLayout(values);
    const callbacks: (() => void)[] = [];
    for (const [index, panel] of ordered.entries()) {
      const onResize = panel.props.onResize;
      if (!onResize) continue;
      const size = {
        asPercentage: next[index],
        inPixels: (next[index] * pixels) / 100,
      };
      const previous = previousSizes.get(panel.id);
      if (
        previous?.asPercentage !== size.asPercentage ||
        previous.inPixels !== size.inPixels
      ) {
        previousSizes.set(panel.id, size);
        callbacks.push(() => onResize(size, panel.id, previous));
      }
    }
    const onChange = props.onLayoutChange;
    const onChanged = originalDrag ? undefined : props.onLayoutChanged;
    notify(() => {
      for (const callback of callbacks) callback();
      onChange?.(values);
      onChanged?.(values, { isUserInteraction });
    });
  }

  function defaults(declaredLayout: Layout | undefined) {
    const declared = ordered.map(
      ({ id, props: panel }) =>
        declaredLayout?.[id] ??
        props.defaultLayout?.[id] ??
        (panel.defaultSize === undefined
          ? undefined
          : percentage(panel.defaultSize, pixels)),
    );
    const sum = declared.reduce<number>(
      (total, value) => total + (value ?? 0),
      0,
    );
    const unspecified = declared.filter((size) => size === undefined).length;
    return declared.map((size) => size ?? (100 - sum) / unspecified);
  }

  function normalizeLayout(sizes: readonly number[]) {
    return normalize(sizes, ordered.map(limits));
  }

  function measure(
    declaredLayout: Layout | undefined,
    nextOrientation: Orientation,
  ) {
    const vertical = nextOrientation === "vertical";
    const axis = vertical ? "offsetHeight" : "offsetWidth";
    const available =
      (vertical ? element.clientHeight : element.clientWidth) -
      Array.from(element.children).reduce(
        (total, child) =>
          total +
          (child.hasAttribute("data-separator")
            ? (child as HTMLElement)[axis]
            : 0),
        0,
      );
    if (available <= 0) return;

    const next = Array.from(element.children).flatMap((child) => {
      const panel = registered.get(child);
      return panel ? [panel] : [];
    });
    const topologyChanged =
      next.length !== ordered.length ||
      next.some(
        (panel, index) =>
          panel !== ordered[index] || panel.id !== orderedIds[index],
      );
    const layoutChanged = declaredLayout !== appliedLayout;
    if (
      !topologyChanged &&
      !layoutChanged &&
      available === pixels &&
      nextOrientation === measuredOrientation
    )
      return;
    finishActiveDrag?.();
    appliedLayout = declaredLayout;
    if (topologyChanged) {
      if (ordered.length) {
        recentLayouts.delete(topologyKey);
        recentLayouts.set(topologyKey, current);
        if (recentLayouts.size > 4) {
          const oldest = recentLayouts.keys().next().value;
          if (oldest !== undefined) recentLayouts.delete(oldest);
        }
      }
      orderedIds = next.map((panel) => panel.id);
      for (const id of expanded.keys())
        if (!orderedIds.includes(id)) expanded.delete(id);
      for (const id of previousSizes.keys())
        if (!orderedIds.includes(id)) previousSizes.delete(id);
      ordered = next;
      topologyKey = JSON.stringify(orderedIds);
      setPanels(next);
    }
    const previousLimits = ordered.map(limits);
    measuredOrientation = nextOrientation;
    pixels = available;
    const measured =
      (layoutChanged || topologyChanged) && declaredLayout
        ? defaults(declaredLayout)
        : topologyChanged
          ? (recentLayouts.get(topologyKey) ?? defaults(declaredLayout))
          : current.map((size, index) =>
              size === previousLimits[index].collapsed
                ? (limits(ordered[index]).collapsed ?? size)
                : size,
            );
    report(normalizeLayout(measured), false, true);
  }

  createEffect(
    () => [props.layout, orientation()] as const,
    ([declaredLayout, direction]) => {
      if (element?.isConnected) measure(declaredLayout, direction);
    },
    { defer: true },
  );

  const measureFromDom = () => measure(props.layout, orientation());
  function scheduleMeasure() {
    if (measureScheduled) return;
    measureScheduled = true;
    queueMicrotask(() => {
      measureScheduled = false;
      if (element.isConnected) measureFromDom();
    });
  }

  function panelHandle(panel: Panel): ResizablePanelHandle {
    const getSize = () => {
      const asPercentage = current[ordered.indexOf(panel)] ?? 0;
      return { asPercentage, inPixels: (asPercentage * pixels) / 100 };
    };
    const isCollapsed = () =>
      getSize().asPercentage === limits(panel).collapsed;
    function resizeTo(target: number, isUserInteraction: boolean) {
      const index = ordered.indexOf(panel);
      if (index < 0) return;
      const other = ordered
        .map((_, otherIndex) => otherIndex)
        .filter((otherIndex) => otherIndex !== index)
        .sort((a, b) => Math.abs(a - index) - Math.abs(b - index));
      const start = current[index];
      const next = transfer(
        current,
        ordered.map(limits),
        [index],
        other,
        target - start,
      );
      if (limits(panel).collapsed === next[index] && start !== next[index]) {
        expanded.set(panel.id, start);
      }
      report(next, isUserInteraction);
    }
    return {
      getSize,
      isCollapsed,
      resize: (size) => resizeTo(percentage(size, pixels), false),
      collapse: () => {
        const collapsed = limits(panel).collapsed;
        if (collapsed !== undefined) resizeTo(collapsed, false);
      },
      expand: () => {
        if (isCollapsed())
          resizeTo(expanded.get(panel.id) ?? limits(panel).min, false);
      },
    };
  }

  const controller = {
    orientation,
    panels,
    layout,
    limits,
    scheduleMeasure,
    panelHandle,
    register(panel: Panel) {
      registered.set(panel.element, panel);
      return () => {
        registered.delete(panel.element);
      };
    },
    split(handle: HTMLDivElement) {
      let previous = handle?.previousElementSibling;
      while (previous) {
        const panel = registered.get(previous);
        if (panel) return panels().indexOf(panel) + 1;
        previous = previous.previousElementSibling;
      }
      return 0;
    },
    dividerDelta(split: number, delta: number, original?: readonly number[]) {
      if (split <= 0 || split >= ordered.length || original !== originalDrag)
        return;
      const constraints = ordered.map(limits);
      const next = resizeDivider(
        original ?? current,
        constraints,
        split,
        delta,
        original === undefined,
      );
      for (let index = 0; index < next.length; index++) {
        const collapsed = constraints[index].collapsed;
        if (next[index] === collapsed && current[index] !== collapsed) {
          expanded.set(ordered[index].id, (original ?? current)[index]);
        }
      }
      report(next, true);
    },
    resetDivider(split: number) {
      if (originalDrag || split <= 0 || split >= ordered.length) return;
      const panel = ordered
        .slice(split - 1, split + 1)
        .find(({ props }) => props.defaultSize !== undefined);
      if (panel?.props.defaultSize !== undefined)
        panelHandle(panel).resize(panel.props.defaultSize);
    },
    toggleDivider(split: number) {
      const panel = ordered[split - 1];
      if (!panel?.props.collapsible || originalDrag) return;
      const { min, collapsed } = limits(panel);
      if (collapsed === undefined) return;
      const size = current[split - 1];
      const target =
        size === collapsed ? (expanded.get(panel.id) ?? min) : collapsed;
      controller.dividerDelta(split, target - size);
    },
    startDrag(finish: () => void) {
      if (originalDrag) return undefined;
      originalDrag = current;
      finishActiveDrag = finish;
      return current;
    },
    finishDrag(original: readonly number[]) {
      if (original !== originalDrag) return;
      originalDrag = undefined;
      finishActiveDrag = undefined;
      if (
        original.some(
          (value, index) => Math.abs(value - current[index]) >= EPSILON,
        )
      ) {
        const values = snapshot();
        const onChanged = props.onLayoutChanged;
        notify(() => onChanged?.(values, { isUserInteraction: true }));
      }
    },
    pointerScale() {
      const vertical = orientation() === "vertical";
      const rect = element.getBoundingClientRect();
      const visualLength = vertical ? rect.height : rect.width;
      const logicalLength = vertical
        ? element.offsetHeight
        : element.offsetWidth;
      const scale =
        visualLength > 0 && logicalLength > 0
          ? logicalLength / visualLength
          : 1;
      return pixels > 0 ? (scale * 100) / pixels : 0;
    },
  };

  onSettled(() => {
    // Child panels register in their own settled callbacks.
    scheduleMeasure();
    const resize = new ResizeObserver(measureFromDom);
    resize.observe(element);
    const children = new MutationObserver(measureFromDom);
    children.observe(element, { childList: true });
    return () => {
      resize.disconnect();
      children.disconnect();
    };
  });

  return (
    <Group value={controller}>
      {/* biome-ignore lint/a11y/useAriaPropsSupportedByRole: The legacy group styling uses this orientation attribute. */}
      <div
        {...rest}
        ref={(node) => {
          element = node;
          props.elementRef?.(node);
        }}
        data-slot="resizable-panel-group"
        data-group=""
        aria-orientation={orientation()}
        class={cn(
          "flex h-full w-full aria-[orientation=vertical]:flex-col",
          props.class,
        )}
        style={{
          display: "flex",
          "flex-direction": orientation() === "vertical" ? "column" : "row",
          "flex-wrap": "nowrap",
          overflow: "hidden",
          ...props.style,
        }}
      >
        {props.children}
      </div>
    </Group>
  );
}

export function ResizablePanel(props: PanelProps) {
  const rest = omit(
    props,
    "defaultSize",
    "minSize",
    "maxSize",
    "collapsible",
    "collapsedSize",
    "onResize",
    "panelRef",
    "class",
    "style",
    "elementRef",
  );
  const group = useGroup();
  const defaultId = createUniqueId();
  const id = () => props.id || defaultId;
  let element!: HTMLDivElement;
  onSettled(() => {
    const panel = {
      get id() {
        return untrack(id);
      },
      element,
      props,
    };
    const unregister = group.register(panel);
    props.panelRef?.(group.panelHandle(panel));
    return unregister;
  });
  createEffect(id, group.scheduleMeasure, { defer: true });

  return (
    <div
      {...rest}
      ref={(node) => {
        element = node;
        props.elementRef?.(node);
      }}
      id={id()}
      data-panel=""
      data-slot="resizable-panel"
      style={{
        display: "flex",
        "min-width": "0",
        "min-height": "0",
        "flex-basis":
          group.layout()[id()] === undefined && props.defaultSize !== undefined
            ? typeof props.defaultSize === "number"
              ? `${props.defaultSize}px`
              : props.defaultSize
            : "0",
        "flex-grow":
          group.layout()[id()] ?? (props.defaultSize === undefined ? 1 : 0),
        "flex-shrink": 1,
      }}
    >
      <div
        class={props.class}
        style={{
          "max-height": "100%",
          "max-width": "100%",
          "flex-grow": 1,
          overflow: "auto",
          ...props.style,
          "touch-action":
            group.orientation() === "horizontal" ? "pan-y" : "pan-x",
        }}
      >
        {props.children}
      </div>
    </div>
  );
}

export function ResizableHandle(props: HandleProps) {
  const rest = omit(
    props,
    "withHandle",
    "disabled",
    "disableDoubleClick",
    "onDragging",
    "elementRef",
  );
  const group = useGroup();
  let handle!: HTMLDivElement;
  let finish: (() => void) | undefined;
  const [dragging, setDragging] = createSignal(false);
  const [hovered, setHovered] = createSignal(false);
  const [focused, setFocused] = createSignal(false);
  const verticalGroup = () => group.orientation() === "vertical";
  const separator = createMemo(() => {
    const panels = group.panels();
    const split = group.split(handle);
    if (split <= 0 || split >= panels.length) return;
    const sizes = group.layout();
    const panel = panels[split - 1];
    const size = sizes[panel.id];
    const limits = panels.map(group.limits);
    const { min, max, collapsed } = limits[split - 1];
    const current = panels.map(({ id }) => sizes[id]);
    return {
      id: panel.id,
      size,
      min: resizeDivider(current, limits, split, (collapsed ?? min) - size)[
        split - 1
      ],
      max: resizeDivider(current, limits, split, max - size)[split - 1],
    };
  });

  function start(event: PointerEvent) {
    if (
      event.defaultPrevented ||
      props.disabled ||
      event.button !== 0 ||
      finish
    )
      return;
    const split = group.split(handle);
    if (split <= 0 || split >= group.panels().length) return;
    const origin = verticalGroup() ? event.clientY : event.clientX;
    const id = event.pointerId;
    const view = handle.ownerDocument.defaultView;
    if (!view) return;
    const abort = () => finish?.();
    const original = group.startDrag(abort);
    if (!original) return;
    const scale = group.pointerScale();
    const move = (next: PointerEvent) => {
      if (next.pointerId !== id) return;
      const distance = (verticalGroup() ? next.clientY : next.clientX) - origin;
      group.dividerDelta(split, distance * scale, original);
    };
    const end = (next: PointerEvent) => {
      if (next.pointerId === id) finish?.();
    };
    const cursor = handle.ownerDocument.body.style.cursor;
    handle.ownerDocument.body.style.cursor = verticalGroup()
      ? "ns-resize"
      : "ew-resize";
    finish = () => {
      view.removeEventListener("pointermove", move, true);
      view.removeEventListener("pointerup", end, true);
      view.removeEventListener("pointercancel", end, true);
      view.removeEventListener("blur", abort);
      handle.ownerDocument.body.style.cursor = cursor;
      finish = undefined;
      setDragging(false);
      group.finishDrag(original);
      props.onDragging?.(false);
    };
    view.addEventListener("pointermove", move, true);
    view.addEventListener("pointerup", end, true);
    view.addEventListener("pointercancel", end, true);
    view.addEventListener("blur", abort);
    event.preventDefault();
    handle.focus({ preventScroll: true });
    setDragging(true);
    props.onDragging?.(true);
  }

  function keyDown(event: KeyboardEvent) {
    if (event.defaultPrevented || props.disabled) return;
    const split = group.split(handle);
    if (event.key === "Enter") {
      group.toggleDivider(split);
    } else if (event.key === "F6") {
      const siblings = Array.from(handle.parentElement?.children ?? []).filter(
        (element): element is HTMLElement =>
          element instanceof HTMLElement &&
          element.hasAttribute("data-separator") &&
          element.tabIndex >= 0,
      );
      const next = siblings.indexOf(handle) + (event.shiftKey ? -1 : 1);
      siblings[(next + siblings.length) % siblings.length]?.focus({
        preventScroll: true,
      });
    } else {
      const forward = verticalGroup() ? "ArrowDown" : "ArrowRight";
      const backward = verticalGroup() ? "ArrowUp" : "ArrowLeft";
      const delta = { Home: -100, End: 100, [forward]: 5, [backward]: -5 }[
        event.key
      ];
      if (delta === undefined) return;
      group.dividerDelta(split, delta);
    }
    event.preventDefault();
  }

  onSettled(() => {
    const listeners = new AbortController();
    const options = { signal: listeners.signal };
    handle.addEventListener("pointerdown", start, options);
    handle.addEventListener("keydown", keyDown, options);
    handle.addEventListener("pointerenter", () => setHovered(true), options);
    handle.addEventListener("pointerleave", () => setHovered(false), options);
    handle.addEventListener("focus", () => setFocused(true), options);
    handle.addEventListener("blur", () => setFocused(false), options);
    handle.addEventListener(
      "dblclick",
      (event) => {
        if (
          !event.defaultPrevented &&
          !props.disabled &&
          !props.disableDoubleClick
        ) {
          group.resetDivider(group.split(handle));
        }
      },
      options,
    );
    return () => listeners.abort();
  });
  onCleanup(() => finish?.());

  return (
    // biome-ignore lint/a11y/useSemanticElements: The interactive separator can contain a grip.
    <div
      {...rest}
      ref={(node) => {
        handle = node;
        props.elementRef?.(node);
      }}
      data-slot="resizable-handle"
      data-separator={
        props.disabled
          ? "disabled"
          : dragging()
            ? "active"
            : focused()
              ? "focus"
              : hovered()
                ? "hover"
                : "inactive"
      }
      role="separator"
      tabindex={props.disabled ? undefined : 0}
      aria-disabled={props.disabled ? "true" : undefined}
      aria-orientation={verticalGroup() ? "horizontal" : "vertical"}
      aria-controls={separator()?.id}
      aria-valuemin={separator()?.min}
      aria-valuemax={separator()?.max}
      aria-valuenow={separator()?.size}
      class={cn(
        "relative z-20 flex w-px select-none items-center justify-center bg-border ring-offset-background after:absolute after:inset-y-0 after:left-1/2 after:w-3 after:-translate-x-1/2 data-[separator=active]:bg-ring/70 data-[separator=hover]:bg-ring/40 focus-visible:ring-1 focus-visible:ring-ring focus-visible:outline-hidden aria-[orientation=horizontal]:h-px aria-[orientation=horizontal]:w-full aria-[orientation=horizontal]:after:left-0 aria-[orientation=horizontal]:after:h-3 aria-[orientation=horizontal]:after:w-full aria-[orientation=horizontal]:after:translate-x-0 aria-[orientation=horizontal]:after:-translate-y-1/2 [&[aria-orientation=horizontal]>div]:rotate-90",
        verticalGroup()
          ? "after:min-h-[12px] pointer-coarse:after:min-h-[24px]"
          : "after:min-w-[12px] pointer-coarse:after:min-w-[24px]",
        props.class,
      )}
      style={{
        "flex-basis": "auto",
        cursor: props.disabled
          ? "not-allowed"
          : verticalGroup()
            ? "ns-resize"
            : "ew-resize",
        ...props.style,
        "flex-grow": 0,
        "flex-shrink": 0,
        "touch-action": "none",
      }}
    >
      {props.withHandle && (
        <div class="z-10 flex h-6 w-1 shrink-0 rounded-lg bg-border" />
      )}
    </div>
  );
}
