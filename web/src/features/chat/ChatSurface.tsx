import {
  applyDrag,
  applyResize,
  clampGeom,
  defaultGeom,
  type Geom,
  type ResizeDir,
} from "@/features/chat/lib/miniWindowGeometry";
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
  props: Parameters<typeof ChatPane>[0] & {
    visible: boolean;
    /** Goes up when a person opens it, which moves the keyboard here. */
    asked: number;
  },
) {
  let surface!: HTMLDivElement;
  let geometry: Geom;
  let placedByUser = false;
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
    () => props.visible,
    (visible) => {
      if (!visible) return;
      const saved = load();
      placedByUser = saved !== undefined;
      geometry = saved ?? defaultGeom(viewport());
      place();
      const resize = () => {
        geometry = placedByUser
          ? clampGeom(geometry, viewport())
          : defaultGeom(viewport());
        place();
      };
      window.addEventListener("resize", resize);
      return () => {
        window.removeEventListener("resize", resize);
        gesture = undefined;
        for (const style of ["left", "top", "width", "height"])
          surface.style.removeProperty(style);
      };
    },
  );
  let answered = 0;
  createEffect(
    () => (props.visible ? props.asked : answered),
    (asked) => {
      if (asked === answered) return;
      answered = asked;
      const frame = requestAnimationFrame(() =>
        (surface.querySelector<HTMLElement>("textarea") ?? surface).focus({
          preventScroll: true,
        }),
      );
      return () => cancelAnimationFrame(frame);
    },
  );
  const begin = (event: PointerEvent, resize?: ResizeDir) => {
    if (event.button !== 0 || gesture) return;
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
    <Portal>
      <div
        ref={surface}
        data-ask-terax={props.visible ? "" : undefined}
        hidden={!props.visible}
        tabindex={-1}
        class="fixed z-40 flex flex-col overflow-hidden rounded-2xl border border-border/60 bg-card shadow-xl outline-none"
        onKeyDown={(event) => {
          // The input keeps Escape while it shows suggestions. WebKit
          // reports the one that ends a composition as key code 229.
          if (
            event.key !== "Escape" ||
            event.defaultPrevented ||
            event.isComposing ||
            event.keyCode === 229 ||
            (event.target instanceof Element &&
              event.target.closest("[role=dialog], [role=menu]"))
          )
            return;
          event.preventDefault();
          props.onClose();
        }}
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
        <ChatPane {...props} />
      </div>
    </Portal>
  );
}
