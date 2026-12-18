import {
  commands,
  type PaneAction_Deserialize,
  type PaneBounds,
  type PaneNode,
  type Tab,
} from "@/core/commands";
import type { PaneRuntime } from "@/features/panes/paneRuntime";
import {
  beginTerminalResizeInteraction,
  endTerminalResizeInteraction,
} from "@/core/terminalResizeInteraction";
import { Button } from "@/ui/button";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/ui/resizable/Resizable";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onCleanup,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import {
  PaneContent,
  type PaneContentData,
  type PaneContentRegistry,
  type PaneLeaf,
  type TerminalTab,
} from "./PaneContent";
import "./panes.css";

type PaneSplit = Extract<PaneNode, { kind: "split" }>;

function firstSlot(node: PaneNode): number {
  return node.kind === "leaf"
    ? (node.slotId ?? node.id)
    : firstSlot(node.children[0]);
}

function panelId(tabId: number, splitId: number, node: PaneNode) {
  return `pane-${tabId}-split-${splitId}-slot-${firstSlot(node)}`;
}

function containsLeaf(node: PaneNode, id: number): boolean {
  return node.kind === "leaf"
    ? node.id === id
    : node.children.some((child) => containsLeaf(child, id));
}

export function paneLeafIds(node: PaneNode): number[] {
  return node.kind === "leaf" ? [node.id] : node.children.flatMap(paneLeafIds);
}

export function capturePaneBounds(container: ParentNode): PaneBounds[] {
  return Array.from(
    container.querySelectorAll<HTMLElement>("[data-pane-leaf]"),
  ).flatMap((element) => {
    if (element.closest('[data-pane-hidden="true"]')) return [];
    const { width, height, left, right, top, bottom } =
      element.getBoundingClientRect();
    const id = Number(element.dataset.paneLeaf);
    return width > 0 &&
      height > 0 &&
      [id, left, right, top, bottom].every(Number.isFinite)
      ? [{ id, left, right, top, bottom }]
      : [];
  });
}

type TerminalProps = {
  tab: TerminalTab;
  visible: boolean;
  maximized: number | undefined;
  activeLeafId: number;
  toggleMaximize(leafId: number): void;
  focusLeaf(leafId: number): void;
  resize(splitId: number, ratios: number[]): Promise<boolean>;
  registry?: PaneContentRegistry;
  runtime?: PaneRuntime;
};

function TerminalLeaf(props: { leaf: PaneLeaf; terminal: TerminalProps }) {
  let element!: HTMLDivElement;
  const focused = () => props.leaf.id === props.terminal.activeLeafId;
  const focus = () => props.terminal.focusLeaf(props.leaf.id);
  const visible = () =>
    props.terminal.visible &&
    (props.terminal.maximized === undefined ||
      props.terminal.maximized === props.leaf.id);
  onSettled(() => {
    element.addEventListener("mousedown", focus, true);
    element.addEventListener("focusin", focus);
    const onDoubleClick = (event: MouseEvent) => {
      // Terminal text selection and other child gestures own their events.
      if (
        props.terminal.tab.tree.kind === "split" &&
        (event.target === element ||
          (event.target instanceof Element &&
            event.target.closest('[data-pane-placeholder="terminal"]')))
      )
        props.terminal.toggleMaximize(props.leaf.id);
    };
    element.addEventListener("dblclick", onDoubleClick);
    if (
      focused() &&
      visible() &&
      element.ownerDocument.activeElement === element.ownerDocument.body
    ) {
      element.focus({ preventScroll: true });
    }
    return () => {
      element.removeEventListener("mousedown", focus, true);
      element.removeEventListener("focusin", focus);
      element.removeEventListener("dblclick", onDoubleClick);
    };
  });
  return (
    <div
      ref={element}
      data-pane-leaf={props.leaf.id}
      data-pane-focused={focused() ? "true" : undefined}
      data-terax-terminal-surface=""
      class="group/pane relative h-full w-full outline-none"
      tabindex={-1}
    >
      <PaneContent
        content={{
          kind: "terminal",
          get tab() {
            return props.terminal.tab;
          },
          get leaf() {
            return props.leaf;
          },
          get visible() {
            return visible();
          },
          get focused() {
            return focused() && visible();
          },
        }}
        registry={props.terminal.registry}
        runtime={props.terminal.runtime}
      />
      <Show when={props.terminal.tab.tree.kind === "split"}>
        <Button
          type="button"
          variant="ghost"
          size="xs"
          class={[
            "absolute z-10 bg-background opacity-0 group-hover/pane:opacity-100 focus-visible:opacity-100",
            props.terminal.tab.blocks ? "bottom-2 left-2" : "top-2 right-2",
          ]}
          onClick={() => props.terminal.toggleMaximize(props.leaf.id)}
        >
          {props.terminal.maximized === props.leaf.id
            ? "Restore panes"
            : "Maximize pane"}
        </Button>
      </Show>
    </div>
  );
}

function TerminalSplit(props: { node: PaneSplit; terminal: TerminalProps }) {
  const idFor = (node: PaneNode) =>
    panelId(props.terminal.tab.id, props.node.id, node);
  const [retryLayout, setRetryLayout] = createSignal(0);
  let lastResize = 0;
  const gesture = {};
  const endGesture = () => endTerminalResizeInteraction(gesture);
  onSettled(() => endGesture);
  const layout = createMemo(
    () =>
      Object.fromEntries(
        props.node.children.map((child, index) => [
          idFor(child),
          (props.node.ratios[index] ?? 1 / props.node.children.length) * 100,
        ]),
      ),
    {
      equals: (prev, next) => {
        const ids = Object.keys(prev);
        return (
          ids.length === Object.keys(next).length &&
          ids.every((id) => prev[id] === next[id])
        );
      },
    },
  );
  const displayedLayout = createMemo(() => {
    retryLayout();
    return { ...layout() };
  });
  return (
    <ResizablePanelGroup
      orientation={props.node.dir === "row" ? "horizontal" : "vertical"}
      layout={displayedLayout()}
      onLayoutChanged={(sizes, { isUserInteraction }) => {
        if (!isUserInteraction || props.terminal.maximized !== undefined)
          return;
        const ratios = props.node.children.map(
          (child) => sizes[idFor(child)] / 100,
        );
        if (!ratios.every(Number.isFinite)) return;
        const resize = ++lastResize;
        void props.terminal.resize(props.node.id, ratios).then((saved) => {
          if (!saved && resize === lastResize)
            setRetryLayout((version) => version + 1);
        });
      }}
    >
      <For each={props.node.children} keyed={firstSlot}>
        {(child, index) => (
          <>
            <Show when={index() > 0}>
              <ResizableHandle
                onDragging={(dragging) =>
                  dragging
                    ? beginTerminalResizeInteraction(gesture)
                    : endGesture()
                }
                onKeyDown={(e) => {
                  if (
                    [
                      "ArrowUp",
                      "ArrowDown",
                      "ArrowLeft",
                      "ArrowRight",
                      "Home",
                      "End",
                    ].includes(e.key)
                  )
                    beginTerminalResizeInteraction(gesture);
                }}
                onKeyUp={endGesture}
                onBlur={endGesture}
                data-pane-hidden={
                  props.terminal.maximized !== undefined ? "true" : undefined
                }
                class="bg-border/50 transition-colors duration-[var(--dur-fast)] after:w-3 hover:bg-border"
              />
            </Show>
            <ResizablePanel
              id={idFor(child())}
              minSize="10%"
              data-pane-hidden={
                props.terminal.maximized !== undefined &&
                !containsLeaf(child(), props.terminal.maximized)
                  ? "true"
                  : undefined
              }
            >
              <TerminalNode node={child()} terminal={props.terminal} />
            </ResizablePanel>
          </>
        )}
      </For>
    </ResizablePanelGroup>
  );
}

function TerminalNode(props: { node: PaneNode; terminal: TerminalProps }) {
  return (
    <Show
      when={props.node.kind === "leaf" ? props.node.id : undefined}
      keyed
      fallback={
        <TerminalSplit
          node={props.node as PaneSplit}
          terminal={props.terminal}
        />
      }
    >
      {(_leafId) => (
        <TerminalLeaf leaf={props.node as PaneLeaf} terminal={props.terminal} />
      )}
    </Show>
  );
}

// A pane tree can remount while a focus command is still in flight.
let focusRequestId = 0;

function TerminalTree(props: {
  tab: TerminalTab;
  visible: boolean;
  registry?: PaneContentRegistry;
  runtime?: PaneRuntime;
  onError?(error: unknown): void;
  onVisibleLeavesChanged?(tabId: number, ids: readonly number[]): void;
}) {
  let element!: HTMLDivElement;
  // Don't hand keyboard input to an older target while a newer request is in flight.
  const [activeLeafId, setActiveLeafId] = createSignal(
    untrack(() => props.tab.activeLeafId),
  );
  const [maximizedLeaf, setMaximizedLeaf] = createSignal<number>();
  const maximized = createMemo(() => {
    const id = maximizedLeaf();
    return id !== undefined &&
      props.tab.tree.kind === "split" &&
      id === activeLeafId() &&
      containsLeaf(props.tab.tree, id)
      ? id
      : undefined;
  });
  let pendingFocus: { leafId: number; requestId: number } | undefined;
  onCleanup(() => {
    pendingFocus = undefined;
  });

  createEffect(
    () => {
      if (!props.onVisibleLeavesChanged) return;
      const id = maximized();
      return {
        tabId: props.tab.id,
        leaves: !props.visible
          ? []
          : id !== undefined
            ? [id]
            : paneLeafIds(props.tab.tree),
      };
    },
    (value) => {
      if (value)
        untrack(() =>
          props.onVisibleLeavesChanged?.(value.tabId, value.leaves),
        );
    },
  );

  const send = async (action: PaneAction_Deserialize) => {
    try {
      await commands.workspacePane(props.tab.id, action);
      return true;
    } catch (error) {
      if (action.kind === "focus" && action !== pendingFocus) return false;
      if (props.onError) props.onError(error);
      else console.error("Could not update pane layout", error);
      return false;
    }
  };

  function focusLeaf(leafId: number) {
    if (
      pendingFocus?.leafId === leafId ||
      (!pendingFocus && props.tab.activeLeafId === leafId)
    )
      return;
    focusRequestId =
      Math.max(focusRequestId, props.tab.lastFocusRequest ?? 0) + 1;
    const pending = {
      kind: "focus",
      leafId,
      requestId: focusRequestId,
    } as const;
    pendingFocus = pending;
    setMaximizedLeaf((id) => (id === leafId ? id : undefined));
    void send(pending).then((focused) => {
      // Success only means Rust accepted the request. The space snapshot
      // acknowledging it may arrive on either side of the command reply.
      if (focused || pendingFocus !== pending) return;
      pendingFocus = undefined;
      syncFocus(props.tab.tree, props.tab.activeLeafId);
      setMaximizedLeaf((id) => (id === leafId ? undefined : id));
    });
  }

  const activeLeaf = createMemo(() =>
    props.visible ? activeLeafId() : undefined,
  );
  function syncFocus(tree: PaneNode, active: number, applied?: number | null) {
    if (
      pendingFocus &&
      ((applied ?? 0) >= pendingFocus.requestId ||
        !containsLeaf(tree, pendingFocus.leafId))
    )
      pendingFocus = undefined;
    const previous = untrack(activeLeafId);
    const next =
      pendingFocus && containsLeaf(tree, previous) ? previous : active;
    setActiveLeafId(next);
    const target = pendingFocus?.leafId ?? next;
    setMaximizedLeaf((id) =>
      tree.kind === "split" && id === target ? id : undefined,
    );
  }

  createEffect(
    () =>
      [
        props.tab.tree,
        props.tab.activeLeafId,
        props.tab.lastFocusRequest,
      ] as const,
    ([tree, active, applied]) => syncFocus(tree, active, applied),
  );
  createEffect(activeLeaf, (id) => {
    if (id === undefined) return;
    const current = element.ownerDocument.activeElement;
    if (current !== element.ownerDocument.body && !element.contains(current))
      return;
    const leaf = element.querySelector<HTMLElement>(`[data-pane-leaf="${id}"]`);
    if (leaf && !leaf.contains(current)) leaf.focus({ preventScroll: true });
  });

  return (
    <div
      ref={element}
      data-pane-tab={props.tab.id}
      class="relative h-full w-full"
    >
      <TerminalNode
        node={props.tab.tree}
        terminal={{
          get tab() {
            return props.tab;
          },
          get visible() {
            return props.visible;
          },
          get activeLeafId() {
            return activeLeafId();
          },
          get maximized() {
            return maximized();
          },
          get runtime() {
            return props.runtime;
          },
          get registry() {
            return props.registry;
          },
          toggleMaximize(leafId) {
            focusLeaf(leafId);
            setMaximizedLeaf((current) =>
              current === leafId ? undefined : leafId,
            );
          },
          focusLeaf,
          resize(splitId, ratios) {
            return send({ kind: "resize", splitId, ratios });
          },
        }}
      />
    </div>
  );
}

export function PaneTree(props: {
  tab: Tab;
  visible?: boolean;
  registry?: PaneContentRegistry;
  runtime?: PaneRuntime;
  onError?(error: unknown): void;
  onVisibleLeavesChanged?(tabId: number, ids: readonly number[]): void;
}) {
  const content = () =>
    ({
      kind: props.tab.kind,
      tab: props.tab,
      visible: props.visible ?? true,
    }) as Exclude<PaneContentData, { kind: "terminal" }>;
  return (
    <Show
      when={props.tab.kind === "terminal"}
      fallback={
        <PaneContent
          content={content()}
          registry={props.registry}
          runtime={props.runtime}
        />
      }
    >
      <TerminalTree
        tab={props.tab as TerminalTab}
        visible={props.visible ?? true}
        registry={props.registry}
        runtime={props.runtime}
        onError={props.onError}
        onVisibleLeavesChanged={props.onVisibleLeavesChanged}
      />
    </Show>
  );
}
