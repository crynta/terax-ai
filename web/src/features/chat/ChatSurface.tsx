import {
  applyDrag,
  applyResize,
  clampGeom,
  defaultGeom,
  type Geom,
  MIN_H,
  type ResizeDir,
} from "@shared/modules/ai/lib/miniWindowGeometry";
import { Portal } from "@solidjs/web";
import { createEffect, For } from "solid-js";
import ChatPane from "./ChatPane";

const key = "terax-ui-mini-window-geom";
const viewport = () => ({ vw: window.innerWidth, vh: window.innerHeight });
const handles = {
  n: "inset-x-3 top-0 h-1.5",
  s: "inset-x-3 bottom-0 h-1.5",
  w: "inset-y-3 left-0 w-1.5",
  e: "inset-y-3 right-0 w-1.5",
  nw: "left-0 top-0 size-3",
  ne: "right-0 top-0 size-3",
  sw: "left-0 bottom-0 size-3",
  se: "right-0 bottom-0 size-3",
};

function load(): Geom | undefined {
  try {
    const g = JSON.parse(localStorage.getItem(key) ?? "null") as Geom | null;
    if (g && [g.x, g.y, g.w, g.h].every(Number.isFinite))
      return clampGeom(g, viewport());
  } catch {}
  return undefined;
}

export default function ChatSurface(
  props: Parameters<typeof ChatPane>[0] & { mini: boolean; expand(): void },
) {
  const composerHost = document.createElement("div");
  let surface!: HTMLDivElement;
  let geometry: Geom;
  let placedByUser = false;
  function fitAboveComposer(): Geom {
    const vp = viewport();
    const standard = defaultGeom(vp);
    const dock = composerHost
      .closest("[data-ai-input-bar]")
      ?.getBoundingClientRect();
    if (!dock?.height) return standard;
    const bottom = Math.min(standard.y + standard.h, dock.top - 8);
    const h = Math.max(MIN_H, Math.min(standard.h, bottom - standard.y));
    return clampGeom({ ...standard, h, y: bottom - h }, vp);
  }
  let gesture:
    | { id: number; x: number; y: number; start: Geom; resize?: ResizeDir }
    | undefined;
  function place() {
    Object.assign(surface.style, {
      left: `${geometry.x}px`,
      top: `${geometry.y}px`,
      width: `${geometry.w}px`,
      height: `${geometry.h}px`,
    });
  }
  createEffect(
    () => props.visible && props.mini,
    (mini) => {
      if (!mini) return;
      const saved = load();
      placedByUser = saved !== undefined;
      geometry = saved ?? fitAboveComposer();
      place();
      const resize = () => {
        geometry = placedByUser
          ? clampGeom(geometry, viewport())
          : fitAboveComposer();
        place();
      };
      const dismissOnEscape = (event: KeyboardEvent) => {
        if (
          event.key === "Escape" &&
          !(
            event.target instanceof Element &&
            event.target.closest("textarea, input, select, [role=dialog]")
          )
        )
          props.onClose();
      };
      const dock = composerHost.closest("[data-ai-input-bar]");
      const observer = new ResizeObserver(resize);
      if (dock) observer.observe(dock);
      window.addEventListener("resize", resize);
      window.addEventListener("keydown", dismissOnEscape);
      return () => {
        observer.disconnect();
        window.removeEventListener("resize", resize);
        window.removeEventListener("keydown", dismissOnEscape);
        gesture = undefined;
        for (const style of ["left", "top", "width", "height"])
          surface.style.removeProperty(style);
      };
    },
  );
  const begin = (event: PointerEvent, resize?: ResizeDir) => {
    if (!props.mini || event.button !== 0 || gesture) return;
    if (
      !resize &&
      !(
        event.target instanceof Element &&
        event.target.closest("[data-drag-chat]") &&
        !event.target.closest("button, input, select, a, [role=button]")
      )
    )
      return;
    gesture = {
      id: event.pointerId,
      x: event.clientX,
      y: event.clientY,
      start: geometry,
      resize,
    };
    surface.setPointerCapture(event.pointerId);
    event.preventDefault();
  };
  const end = (event: PointerEvent) => {
    if (event.pointerId !== gesture?.id) return;
    gesture = undefined;
    try {
      localStorage.setItem(key, JSON.stringify(geometry));
    } catch {}
  };
  return (
    <>
      {composerHost}
      <Portal>
        <div
          ref={surface}
          data-ai-mini-window={props.mini ? "" : undefined}
          hidden={!props.mini}
          class="fixed z-40 flex flex-col overflow-hidden rounded-2xl border border-border/60 bg-card shadow-xl"
          onPointerDown={(event) => begin(event)}
          onPointerMove={(event) => {
            if (!gesture || gesture.id !== event.pointerId) return;
            const dx = event.clientX - gesture.x,
              dy = event.clientY - gesture.y;
            placedByUser = true;
            geometry = gesture.resize
              ? applyResize(gesture.start, gesture.resize, dx, dy, viewport())
              : applyDrag(gesture.start, dx, dy, viewport());
            place();
          }}
          onPointerUp={end}
          onLostPointerCapture={end}
        >
          <For each={Object.entries(handles)}>
            {([dir, css]) => (
              <div
                aria-hidden="true"
                class={`absolute z-10 touch-none ${css}`}
                style={{ cursor: `${dir}-resize` }}
                onPointerDown={(event) => begin(event, dir as ResizeDir)}
              />
            )}
          </For>
          <ChatPane
            {...props}
            composerHost={composerHost}
            onExpand={props.expand}
          />
        </div>
      </Portal>
    </>
  );
}
