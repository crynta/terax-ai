import type { JSX } from "@solidjs/web";
import {
  createContext,
  createSignal,
  omit,
  onSettled,
  untrack,
  useContext,
} from "solid-js";

type Animation = "instant" | "smooth";

export interface StickToBottomProps extends JSX.HTMLAttributes<HTMLDivElement> {
  initial?: Animation | false;
  resize?: Animation;
}

interface ContentProps extends JSX.HTMLAttributes<HTMLDivElement> {
  scrollClass?: string;
}

interface FollowContext {
  isAtBottom: () => boolean;
  scrollToBottom: (animation?: Animation) => Promise<boolean>;
  stopScroll: () => void;
  attach: (scroll: HTMLDivElement, content: HTMLDivElement) => () => void;
}

const Context = createContext<FollowContext>();
const NEAR_BOTTOM = 70;
const FRAME_MS = 1000 / 60;

export function useStickToBottomContext() {
  return useContext(Context);
}

function Root(props: StickToBottomProps) {
  const rest = omit(props, "initial", "resize");
  let following = untrack(() => props.initial !== false);
  const [isAtBottom, setIsAtBottom] = createSignal(following);
  let drive: FollowContext["scrollToBottom"] = async () => false;
  let stop = () => {
    following = false;
    setIsAtBottom(false);
  };

  const attach: FollowContext["attach"] = (scroll, content) => {
    let lastTop = scroll.scrollTop;
    let lastTarget = 0;
    let frame: number | undefined;
    let animation: Animation = props.initial || props.resize || "smooth";
    let tick: number | undefined;
    let velocity = 0;
    let fractional = 0;
    let pointerDown = false;
    let done: ((reached: boolean) => void) | undefined;
    const win = scroll.ownerDocument.defaultView ?? window;
    const reduceMotion = win.matchMedia?.("(prefers-reduced-motion: reduce)");
    const target = () => Math.max(0, scroll.scrollHeight - scroll.clientHeight);
    const nearBottom = () => target() - scroll.scrollTop <= NEAR_BOTTOM;
    const updateBottom = () => setIsAtBottom(following || nearBottom());

    const finish = (reached: boolean) => {
      if (frame !== undefined) win.cancelAnimationFrame(frame);
      frame = undefined;
      tick = undefined;
      velocity = 0;
      fractional = 0;
      done?.(reached);
      done = undefined;
    };

    const selecting = () => {
      if (!pointerDown) return false;
      const selection = win.getSelection();
      return Boolean(
        selection?.rangeCount &&
          !selection.isCollapsed &&
          selection.getRangeAt(0).intersectsNode(content),
      );
    };

    const writeTop = (top: number) => {
      scroll.scrollTop = top;
      // A delayed event for our assignment cannot look like a user scroll.
      lastTop = scroll.scrollTop;
    };

    const step = (now: number) => {
      frame = undefined;
      const bottom = target();
      const before = scroll.scrollTop;
      const remaining = bottom - before;
      if (animation === "instant" || reduceMotion?.matches || remaining <= 1) {
        writeTop(bottom);
        finish(true);
        return;
      }

      const elapsed =
        tick === undefined ? 1 : Math.min((now - tick) / FRAME_MS, 2);
      tick = now;
      velocity = (0.7 * velocity + 0.05 * remaining) / 1.25;
      fractional += velocity * elapsed;
      writeTop(Math.min(bottom, before + fractional));
      fractional -= lastTop - before;
      if (lastTop === bottom) finish(true);
      else frame = win.requestAnimationFrame(step);
    };

    const schedule = (behavior: Animation) => {
      if (!following || frame !== undefined) return;
      animation = behavior;
      if (selecting()) return;
      if (target() === scroll.scrollTop) {
        finish(true);
        return;
      }
      frame = win.requestAnimationFrame(step);
    };

    stop = () => {
      following = false;
      finish(false);
      updateBottom();
    };

    drive = (behavior = "smooth") => {
      finish(false);
      following = true;
      updateBottom();
      return new Promise((resolve) => {
        done = resolve;
        schedule(behavior);
      });
    };

    const resize = () => {
      const bottom = target();
      // Geometry can clamp scrollTop before the browser delivers a scroll event.
      if (bottom < lastTarget && nearBottom()) following = true;
      lastTarget = bottom;
      lastTop = scroll.scrollTop;
      updateBottom();
      schedule(props.resize ?? "smooth");
    };

    const handleScroll = () => {
      const top = scroll.scrollTop;
      const bottom = target();
      const clamped = bottom < lastTarget && top === bottom;
      if (top < lastTop && !clamped) stop();
      if (top > lastTop && nearBottom()) following = true;
      lastTop = top;
      updateBottom();
    };

    const handleWheel = (event: WheelEvent) => {
      if (event.deltaY >= 0 || target() === 0) return;
      // A wheel gesture in a nested scroller belongs to that element.
      for (const element of event.composedPath()) {
        if (element === scroll) break;
        if (
          element instanceof HTMLElement &&
          element.scrollTop > 0 &&
          /auto|scroll/.test(win.getComputedStyle(element).overflowY)
        ) {
          return;
        }
      }
      stop();
    };

    const beginSelection = () => {
      pointerDown = true;
    };

    const endSelection = () => {
      if (!pointerDown) return;
      pointerDown = false;
      schedule(animation);
    };

    const handleSelectionChange = () => {
      if (!selecting() || frame === undefined) return;
      win.cancelAnimationFrame(frame);
      frame = undefined;
      tick = undefined;
    };

    scroll.addEventListener("scroll", handleScroll, { passive: true });
    scroll.addEventListener("wheel", handleWheel, { passive: true });
    scroll.addEventListener("pointerdown", beginSelection);
    win.addEventListener("pointerup", endSelection);
    win.addEventListener("pointercancel", endSelection);
    win.addEventListener("blur", endSelection);
    scroll.ownerDocument.addEventListener(
      "selectionchange",
      handleSelectionChange,
    );

    const observer = new ResizeObserver(resize);
    observer.observe(scroll);
    observer.observe(content);
    lastTarget = target();
    updateBottom();
    if (props.initial !== false) schedule(props.initial ?? "smooth");

    return () => {
      observer.disconnect();
      scroll.removeEventListener("scroll", handleScroll);
      scroll.removeEventListener("wheel", handleWheel);
      scroll.removeEventListener("pointerdown", beginSelection);
      win.removeEventListener("pointerup", endSelection);
      win.removeEventListener("pointercancel", endSelection);
      win.removeEventListener("blur", endSelection);
      scroll.ownerDocument.removeEventListener(
        "selectionchange",
        handleSelectionChange,
      );
      finish(false);
      drive = async () => false;
    };
  };

  return (
    <Context
      value={{
        isAtBottom,
        scrollToBottom: (animation) => drive(animation),
        stopScroll: () => stop(),
        attach,
      }}
    >
      <div {...rest} />
    </Context>
  );
}

function Content(props: ContentProps) {
  const context = useStickToBottomContext();
  const rest = omit(props, "scrollClass", "ref");
  let scroll!: HTMLDivElement;
  let content!: HTMLDivElement;

  onSettled(() => context.attach(scroll, content));

  return (
    <div
      ref={scroll}
      class={props.scrollClass}
      style={{
        height: "100%",
        width: "100%",
        overflow: "auto",
        "scroll-behavior": "auto",
        "scrollbar-gutter": "stable both-edges",
      }}
    >
      <div
        {...rest}
        ref={[
          (element) => {
            content = element;
          },
          props.ref,
        ]}
      />
    </div>
  );
}

export const StickToBottom = Object.assign(Root, { Content });
