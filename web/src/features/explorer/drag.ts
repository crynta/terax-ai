import { nativeDropClientPoint } from "@shared/lib/nativeDropPoint";
import { IS_WINDOWS } from "@shared/lib/platform";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { createEffect, createSignal, onCleanup } from "solid-js";

type Hit = { inside: boolean; path: string | null };
export type ExplorerPathDropTarget = {
  updateTarget(x: number, y: number): boolean;
  dropPath(paths: string[], x: number, y: number): boolean;
  clearTarget(): void;
};
type Target = { hit: Hit; destination: string };
type Options = {
  enabled(): boolean;
  viewport(): HTMLElement | undefined;
  target(hit: Hit): string;
  parent(path: string): string;
  selected(path: string): string[];
  label(path: string): string;
  onInternalDrop(sources: string[], target: Target, copy: boolean): void;
  onExternalDrop(sources: string[], destination: string): void;
  pathDropTarget(): ExplorerPathDropTarget | undefined;
  onError(error: unknown): void;
};

function hitWithin(viewport: HTMLElement, element: Element | null): Hit {
  const inside = viewport.contains(element);
  return {
    inside,
    path: inside
      ? (element?.closest<HTMLElement>("[data-fs-path]")?.dataset.fsPath ??
        null)
      : null,
  };
}

export function createExplorerDrag(options: Options) {
  const [destination, setDestination] = createSignal<string | null>(null);
  const [label, setLabel] = createSignal("");
  let ghost: HTMLElement | undefined;
  let cleanup: (() => void) | undefined;
  let suppressClick = false;
  let clickTimer: ReturnType<typeof setTimeout> | undefined;
  let x = 0;
  let y = 0;

  function position() {
    if (ghost) ghost.style.transform = `translate(${x + 12}px, ${y + 8}px)`;
  }
  function hitAt(clientX: number, clientY: number) {
    const viewport = options.viewport();
    return viewport
      ? hitWithin(viewport, document.elementFromPoint(clientX, clientY))
      : { inside: false, path: null };
  }

  createEffect(options.enabled, (enabled) => {
    if (!enabled || !isTauri()) return;
    let live = true;
    let unlisten: (() => void) | undefined;
    void getCurrentWebview()
      .onDragDropEvent(({ payload }) => {
        if (!live || !options.enabled()) return;
        if (payload.type === "leave") {
          setDestination(null);
          return;
        }
        const { x, y } = nativeDropClientPoint(
          payload.position,
          IS_WINDOWS,
          window.devicePixelRatio,
        );
        const hit = hitAt(x, y);
        const target = hit.inside ? options.target(hit) : null;
        if (payload.type === "drop") {
          setDestination(null);
          if (target && payload.paths.length)
            options.onExternalDrop(payload.paths, target);
        } else setDestination(target);
      })
      .then(
        (remove) => {
          if (live) unlisten = remove;
          else remove();
        },
        (error) => {
          if (live) options.onError(error);
        },
      );
    return () => {
      live = false;
      unlisten?.();
      setDestination(null);
    };
  });

  createEffect(options.enabled, (enabled) => {
    if (!enabled) cleanup?.();
  });
  onCleanup(() => {
    cleanup?.();
    clearTimeout(clickTimer);
  });

  return {
    label,
    destination,
    ghostRef(element: HTMLDivElement) {
      ghost = element;
      position();
    },
    pointerDown(event: PointerEvent) {
      const viewport = options.viewport();
      if (
        !viewport ||
        !options.enabled() ||
        event.button !== 0 ||
        !(event.target instanceof Element)
      )
        return;
      const path = hitWithin(viewport, event.target).path;
      if (!path) return;
      const source: string = path;
      cleanup?.();
      let sources: string[] | undefined;
      let previousTarget: string | null | undefined;
      let previousCopy = false;

      function move(next: PointerEvent) {
        if (next.pointerId !== event.pointerId) return;
        if (!sources) {
          if (
            Math.hypot(
              next.clientX - event.clientX,
              next.clientY - event.clientY,
            ) < 5
          )
            return;
          sources = options.selected(source);
          setLabel(
            sources.length > 1
              ? `${sources.length} items`
              : options.label(source),
          );
        }
        x = next.clientX;
        y = next.clientY;
        position();
        const hit = hitAt(x, y);
        const terminal = options.pathDropTarget()?.updateTarget(x, y);
        const target = hit.inside && !terminal ? options.target(hit) : null;
        if (target === previousTarget && next.altKey === previousCopy) return;
        previousTarget = target;
        previousCopy = next.altKey;
        const unchanged =
          !next.altKey &&
          sources.every((path) => options.parent(path) === target);
        const recursive =
          !!target &&
          sources.some(
            (path) => target === path || target.startsWith(`${path}/`),
          );
        setDestination(recursive || unchanged ? null : target);
      }

      function detach() {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", finish);
        window.removeEventListener("pointercancel", cancel);
        window.removeEventListener("blur", detach);
        cleanup = undefined;
        setLabel("");
        setDestination(null);
        options.pathDropTarget()?.clearTarget();
      }

      function finish(next: PointerEvent) {
        if (next.pointerId !== event.pointerId) return;
        const active = sources && options.enabled();
        const hit = active ? hitAt(next.clientX, next.clientY) : undefined;
        const terminalHandled =
          sources &&
          active &&
          options
            .pathDropTarget()
            ?.dropPath(sources, next.clientX, next.clientY);
        detach();
        if (!sources || !active || !hit) return;
        suppressClick = true;
        clearTimeout(clickTimer);
        clickTimer = setTimeout(() => {
          suppressClick = false;
        }, 0);
        if (!terminalHandled && hit.inside) {
          const destination = options.target(hit);
          if (
            !sources.some(
              (path) =>
                destination === path || destination.startsWith(`${path}/`),
            )
          ) {
            options.onInternalDrop(sources, { hit, destination }, next.altKey);
          }
        }
      }

      function cancel(next: PointerEvent) {
        if (next.pointerId === event.pointerId) detach();
      }

      cleanup = detach;
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", finish);
      window.addEventListener("pointercancel", cancel);
      window.addEventListener("blur", detach);
    },
    suppressClick() {
      if (!suppressClick) return false;
      suppressClick = false;
      return true;
    },
  };
}
