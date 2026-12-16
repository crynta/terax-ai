import type { JSX } from "@solidjs/web";
import {
  createContext,
  createEffect,
  createSignal,
  createUniqueId,
  omit,
  Show,
  untrack,
  useContext,
} from "solid-js";

const CollapsibleContext = createContext<{
  contentId: string;
  open: () => boolean;
  disabled: () => boolean;
  toggle: () => void;
}>();

export function Collapsible(
  props: JSX.IntrinsicElements["div"] & {
    open?: boolean;
    defaultOpen?: boolean;
    disabled?: boolean;
    onOpenChange?: (open: boolean) => void;
  },
) {
  const rest = omit(
    props,
    "open",
    "defaultOpen",
    "disabled",
    "onOpenChange",
    "children",
  );
  const [local, setLocal] = createSignal(
    untrack(() => props.defaultOpen ?? false),
  );
  const open = () => props.open ?? local();
  const context = {
    contentId: createUniqueId(),
    open,
    disabled: () => !!props.disabled,
    toggle() {
      const next = !open();
      if (props.open === undefined) setLocal(next);
      props.onOpenChange?.(next);
    },
  };
  return (
    <div
      data-slot="collapsible"
      data-state={open() ? "open" : "closed"}
      data-disabled={context.disabled() ? "" : undefined}
      {...rest}
    >
      <CollapsibleContext value={context}>{props.children}</CollapsibleContext>
    </div>
  );
}

export function CollapsibleTrigger(props: JSX.IntrinsicElements["button"]) {
  const context = useContext(CollapsibleContext);
  const rest = omit(props, "onClick", "disabled");
  return (
    <button
      type="button"
      data-slot="collapsible-trigger"
      data-state={context.open() ? "open" : "closed"}
      data-disabled={context.disabled() ? "" : undefined}
      aria-expanded={context.open() ? "true" : "false"}
      aria-controls={context.contentId}
      disabled={context.disabled() || props.disabled}
      {...rest}
      onClick={(event) => {
        const handler = props.onClick;
        if (typeof handler === "function") handler(event);
        else handler?.[0](handler[1], event);
        if (!event.defaultPrevented) context.toggle();
      }}
    />
  );
}

export function CollapsibleContent(
  props: JSX.IntrinsicElements["div"] & { forceMount?: boolean },
) {
  const context = useContext(CollapsibleContext);
  const rest = omit(
    props,
    "ref",
    "forceMount",
    "children",
    "onAnimationEnd",
    "onAnimationCancel",
  );
  const [present, setPresent] = createSignal(untrack(context.open));
  const [element, setElement] = createSignal<HTMLDivElement>();
  const visible = () => props.forceMount || context.open() || present();

  createEffect(
    () => [element(), context.open()] as const,
    ([content, open]) => {
      if (!content) return;
      if (open) setPresent(true);
      if (
        !open &&
        getComputedStyle(content).animationName !== "terax-collapsible-up"
      ) {
        setPresent(false);
        return;
      }
      content.style.setProperty(
        "--radix-collapsible-content-height",
        `${content.scrollHeight}px`,
      );
    },
  );

  function finishAnimation(event: AnimationEvent) {
    if (
      event.target === event.currentTarget &&
      event.animationName === "terax-collapsible-up" &&
      !context.open()
    ) {
      setPresent(false);
    }
  }

  return (
    <div
      {...rest}
      ref={[props.ref, (content) => setElement(content)]}
      data-slot="collapsible-content"
      id={context.contentId}
      data-state={context.open() ? "open" : "closed"}
      data-disabled={context.disabled() ? "" : undefined}
      hidden={!visible()}
      inert={!context.open() && !props.forceMount}
      onAnimationEnd={(event) => {
        const handler = props.onAnimationEnd;
        if (typeof handler === "function") handler(event);
        else handler?.[0](handler[1], event);
        finishAnimation(event);
      }}
      onAnimationCancel={(event) => {
        const handler = props.onAnimationCancel;
        if (typeof handler === "function") handler(event);
        else handler?.[0](handler[1], event);
        finishAnimation(event);
      }}
    >
      <Show when={visible()}>{props.children}</Show>
    </div>
  );
}
