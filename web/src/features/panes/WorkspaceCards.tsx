import { reportError } from "@/app/close";
import { type Card, commands, type WorkspaceLayout } from "@/core/commands";
import {
  beginTerminalResizeInteraction,
  endTerminalResizeInteraction,
} from "@/core/terminalResizeInteraction";
import { Icon } from "@/ui/Icon";
import { resizeDivider } from "@/ui/resizable/layout";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onCleanup,
  Show,
  type Element as View,
} from "solid-js";
import { moveCards } from "./cardMotion";

type Split = Extract<WorkspaceLayout, { kind: "split" }>;
type Rect = { left: number; top: number; width: number; height: number };
type Divider = { split: Split; index: number; parent: Rect; line: Rect };
const full = { left: 0, top: 0, width: 100, height: 100 };

// Keep content in its original DOM node when the layout changes. Only the
// chrome and the rectangles for the shared terminal canvas move.
export function projectCards(
  node: WorkspaceLayout,
  edit?: { id: number; ratios: number[] },
) {
  const cards: Card[] = [];
  const rects = new Map<number, Rect>();
  const dividers: Divider[] = [];
  function visit(next: WorkspaceLayout, rect: Rect) {
    if (next.kind === "card") {
      cards.push(next);
      rects.set(next.activeTabId, rect);
      return;
    }
    const sizes =
      edit?.id === next.id && edit.ratios.length === next.children.length
        ? edit.ratios
        : next.ratios;
    const row = next.dir === "row";
    const start = row ? "left" : "top",
      span = row ? "width" : "height";
    let edge = rect[start];
    next.children.forEach((child, index) => {
      if (index)
        dividers.push({
          split: next,
          index,
          parent: rect,
          line: { ...rect, [start]: edge, [span]: 0 },
        });
      const length = rect[span] * sizes[index];
      visit(child, { ...rect, [start]: edge, [span]: length });
      edge += length;
    });
  }
  visit(node, full);
  return { cards, rects, dividers };
}

export function cardStyle(rect?: Rect) {
  if (!rect) return;
  const { left, top, width, height } = rect;
  return {
    left: `${left}%`,
    top: `${top}%`,
    right: `${100 - left - width}%`,
    bottom: `${100 - top - height}%`,
  };
}

export function createCardLayout(
  tree: () => WorkspaceLayout | undefined,
  active: () => number | undefined,
) {
  const [edit, setEdit] = createSignal<{ id: number; ratios: number[] }>();
  const [max, setMax] = createSignal<number>();
  const layout = createMemo(() => {
    const node = tree();
    return node && projectCards(node, edit());
  });
  const zoomed = createMemo(() => {
    const id = max();
    return (
      (id !== undefined &&
        layout()?.cards.length !== 1 &&
        layout()?.cards.find(
          (c) => c.tabs.includes(id) && c.tabs.includes(active() ?? -1),
        )) ||
      undefined
    );
  });
  createEffect(
    () => ({
      card: zoomed(),
      all: layout()?.cards ?? [],
      id: max(),
      now: active() ?? -1,
    }),
    ({ card, all, id, now }, previous) => {
      const before = previous?.card;
      if (!before || id === undefined) return;
      const [home, moved] = all.filter((c) =>
        c.tabs.some((tab) => before.tabs.includes(tab)),
      );
      if (card && !moved) return;
      // Closing a tab keeps the card maximized. One that moved out has to be
      // seen where it went.
      const closed =
        all.length > 1 &&
        !moved &&
        home?.tabs.includes(now) &&
        !home.tabs.includes(id);
      setMax(closed ? now : undefined);
    },
  );
  return {
    layout,
    zoomed,
    setMax,
    setEdit,
    rect: (id: number) =>
      zoomed() ? (id === active() ? full : undefined) : layout()?.rects.get(id),
    shown: (id: number) =>
      id === active() || (!zoomed() && !!layout()?.rects.has(id)),
  };
}
type Model = ReturnType<typeof createCardLayout>;

const line = (d: string) =>
  [
    ["path", { d, stroke: "currentColor", strokeLinecap: "round", key: 0 }],
  ] as const;
const tile = "M6 3h12q3 0 3 3v12q0 3-3 3H6q-3 0-3-3V6q0-3 3-3Z";
export const splitIcons = {
  row: line(`${tile}M12 3v18`),
  col: line(`${tile}M3 12h18`),
};
const maximizeIcon = line("M3 9V3h6M15 3h6v6M21 15v6h-6M9 21H3v-6");
const restoreIcon = line("M9 3v6H3M21 9h-6V3M15 21v-6h6M3 15h6v6");

export function CardControls(props: {
  split?(dir: "row" | "col"): void;
  maximize?(): void;
  maximized?: boolean;
}) {
  const button = (
    name: () => string,
    icon: () => ReturnType<typeof line>,
    action: () => void,
  ) => (
    <button
      type="button"
      class="card-action"
      aria-label={name()}
      title={name()}
      onClick={action}
    >
      <Icon icon={icon()} size={16} strokeWidth={2} />
    </button>
  );
  const split = (name: string, dir: "row" | "col") =>
    button(
      () => name,
      () => splitIcons[dir],
      () => props.split?.(dir),
    );
  return (
    <div class="card-tools" data-maximized={props.maximized ? "" : undefined}>
      <Show when={!!props.split}>
        {split("Split right", "row")}
        {split("Split down", "col")}
      </Show>
      <Show when={!!props.maximize}>
        {button(
          () => (props.maximized ? "Restore panes" : "Maximize pane"),
          () => (props.maximized ? restoreIcon : maximizeIcon),
          () => props.maximize?.(),
        )}
      </Show>
    </div>
  );
}

const named = ({ cards, rects }: ReturnType<typeof projectCards>) =>
  new Map(
    cards.flatMap((card) => {
      const rect = rects.get(card.activeTabId);
      return rect ? [[card.tabs[0], rect] as const] : [];
    }),
  );

export function CardHeaders(props: {
  model: Model;
  active: number;
  render: (card: () => Card) => View;
  split?(id: number, dir: "row" | "col"): void;
  focus: (id: number) => void;
}) {
  const layout = props.model;
  const cards = () => layout.layout()?.cards ?? [];
  const frames = new Set<HTMLElement>();
  let motion: Animation[] = [];
  // By the tab that names a card, which stays while its active tab changes.
  createEffect(
    () => (layout.zoomed() ? undefined : layout.layout()),
    (now, before) => {
      if (!now) for (const one of motion.splice(0)) one.cancel();
      else if (before) {
        const started = moveCards(frames, named(before), named(now));
        if (started.length) motion = started;
      }
    },
  );
  return (
    <>
      <For each={cards()} keyed={(c) => c.tabs[0]}>
        {(card) => {
          const id = () => card().activeTabId;
          let element: HTMLElement | undefined;
          onCleanup(() => element && frames.delete(element));
          return (
            <div
              ref={(frame) => {
                element = frame;
                frames.add(frame);
              }}
              data-card={id()}
              data-name={card().tabs[0]}
              class="workspace-card"
              hidden={!layout.shown(id())}
              data-current={props.active === id() ? "" : undefined}
              style={cardStyle(layout.rect(id()))}
            >
              <div
                class="card-header"
                data-many={card().tabs.length > 1 ? "" : undefined}
                onFocusIn={() => props.focus(id())}
              >
                {props.render(card)}
                <CardControls
                  split={
                    props.split && cards().length < 4
                      ? (dir) => {
                          layout.setMax(undefined);
                          props.split?.(id(), dir);
                        }
                      : undefined
                  }
                  maximize={
                    cards().length > 1
                      ? () => {
                          props.focus(id());
                          layout.setMax(layout.zoomed() ? undefined : id());
                        }
                      : undefined
                  }
                  maximized={!!layout.zoomed()}
                />
              </div>
            </div>
          );
        }}
      </For>
      <For
        each={layout.zoomed() ? [] : layout.layout()?.dividers}
        keyed={(d) => `${d.split.id}-${d.index}`}
      >
        {(d) => (
          <DividerHandle item={d()} model={layout} tabId={props.active} />
        )}
      </For>
    </>
  );
}

function DividerHandle(props: { item: Divider; model: Model; tabId: number }) {
  const row = () => props.item.split.dir === "row";
  let drag:
    | {
        pointer: number;
        start: number;
        size: number;
        split: Split;
        index: number;
        next?: number[];
      }
    | undefined;
  const gesture = {};
  const cancel = () => {
    if (!drag) return;
    drag = undefined;
    props.model.setEdit(undefined);
    endTerminalResizeInteraction(gesture);
  };
  onCleanup(cancel);
  const position = (e: PointerEvent) => (row() ? e.clientX : e.clientY);
  const resized = (node: Split, i: number, delta: number) => {
    const values = node.ratios.map((n) => n * 100);
    return resizeDivider(
      values,
      values.map(() => ({ min: 10, max: 100 })),
      i,
      delta,
    ).map((n) => n / 100);
  };
  let revision = 0;
  const commit = (ratios: number[]) => {
    const ticket = ++revision;
    const edit = { id: props.item.split.id, ratios };
    props.model.setEdit(edit);
    void commands
      .workspaceCommand({
        kind: "resizeCards",
        tabId: props.tabId,
        splitId: edit.id,
        ratios,
      })
      .catch(reportError)
      .finally(() => {
        if (ticket === revision)
          props.model.setEdit((v) => (v === edit ? undefined : v));
      });
  };
  const value = () =>
    props.item.split.ratios
      .slice(0, props.item.index)
      .reduce((a, b) => a + b, 0) * 100;
  return (
    // biome-ignore lint/a11y/useSemanticElements: this is an interactive splitter with a value, not a document break.
    <div
      role="separator"
      tabindex={0}
      aria-label={row() ? "Resize columns" : "Resize rows"}
      aria-orientation={row() ? "vertical" : "horizontal"}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(value())}
      class="card-divider"
      style={cardStyle(props.item.line)}
      onPointerDown={(e) => {
        if (e.button !== 0 || drag) return;
        const axis = row() ? "width" : "height";
        const parent = e.currentTarget.parentElement;
        if (!parent) return;
        const size =
          (parent.getBoundingClientRect()[axis] * props.item.parent[axis]) /
          100;
        if (!size) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        drag = {
          pointer: e.pointerId,
          start: position(e),
          size,
          split: props.item.split,
          index: props.item.index,
        };
        beginTerminalResizeInteraction(gesture);
      }}
      onPointerMove={(e) => {
        if (!drag || drag.pointer !== e.pointerId) return;
        drag.next = resized(
          drag.split,
          drag.index,
          ((position(e) - drag.start) * 100) / drag.size,
        );
        props.model.setEdit({ id: drag.split.id, ratios: drag.next });
      }}
      onPointerUp={(e) => {
        if (!drag || drag.pointer !== e.pointerId) return;
        const next = drag.next;
        cancel();
        if (next) commit(next);
      }}
      onLostPointerCapture={(e) => {
        if (drag?.pointer === e.pointerId) cancel();
      }}
      onKeyDown={(e) => {
        const delta =
          e.key === "Home"
            ? -100
            : e.key === "End"
              ? 100
              : e.key === (row() ? "ArrowLeft" : "ArrowUp")
                ? -5
                : e.key === (row() ? "ArrowRight" : "ArrowDown")
                  ? 5
                  : 0;
        if (!delta) return;
        e.preventDefault();
        e.stopPropagation();
        commit(resized(props.item.split, props.item.index, delta));
      }}
    />
  );
}
