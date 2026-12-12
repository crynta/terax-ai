import {
  createSignal,
  createUniqueId,
  lazy,
  Loading,
  Show,
  type Element,
} from "solid-js";

const Panel = lazy(() => import("./AnchoredPopover"));

export function Popover(props: {
  label: string;
  side?: "top" | "bottom";
  align?: "start" | "end";
  class?: string;
  offset?: number;
  initialFocus?: string;
  onOpen?: () => void;
  trigger: (trigger: {
    id: string;
    open(): boolean;
    toggle(event: MouseEvent & { currentTarget: HTMLButtonElement }): void;
  }) => Element;
  children: (close: () => void) => Element;
}) {
  const id = createUniqueId();
  const [anchor, setAnchor] = createSignal<HTMLButtonElement>();
  const close = () => setAnchor(undefined);
  return (
    <>
      {props.trigger({
        id,
        open: () => !!anchor(),
        toggle: (event) => {
          if (anchor()) close();
          else {
            setAnchor(event.currentTarget);
            props.onOpen?.();
          }
        },
      })}
      <Show when={anchor()} keyed>
        {(el) => (
          <Loading>
            <Panel
              id={id}
              anchor={el}
              label={props.label}
              placement={`${props.side ?? "bottom"}-${props.align ?? "start"}`}
              offset={props.offset}
              class={props.class}
              initialFocus={props.initialFocus}
              onClose={close}
            >
              {props.children(close)}
            </Panel>
          </Loading>
        )}
      </Show>
    </>
  );
}
