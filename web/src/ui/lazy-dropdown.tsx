import type { Item } from "@kobalte/core/dropdown-menu";
import {
  createSignal,
  createUniqueId,
  lazy,
  Loading,
  Show,
  type Element,
} from "solid-js";

const Panel = lazy(() => import("./dropdown-panel"));

export function LazyDropdown(props: {
  label: string;
  class: string;
  onOpen?: () => void;
  trigger: (bindings: {
    "aria-haspopup": "menu";
    "aria-expanded": "true" | "false";
    "aria-controls": string | undefined;
    onClick(event: MouseEvent & { currentTarget: HTMLButtonElement }): void;
    onKeyDown(
      event: KeyboardEvent & { currentTarget: HTMLButtonElement },
    ): void;
  }) => Element;
  children: (close: () => void, item: typeof Item) => Element;
}) {
  const id = createUniqueId();
  const [anchor, setAnchor] = createSignal<HTMLButtonElement>();
  const close = () => setAnchor(undefined);
  const open = (button: HTMLButtonElement) => {
    setAnchor(button);
    props.onOpen?.();
  };
  return (
    <>
      {props.trigger({
        "aria-haspopup": "menu",
        get "aria-expanded"() {
          return anchor() ? "true" : "false";
        },
        get "aria-controls"() {
          return anchor() ? id : undefined;
        },
        onClick: (event) => {
          if (anchor()) close();
          else open(event.currentTarget);
        },
        onKeyDown: (event) => {
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            if (!anchor()) open(event.currentTarget);
          }
        },
      })}
      <Show when={anchor()} keyed>
        {(button) => (
          <Loading>
            <Panel
              anchor={button}
              label={props.label}
              class={props.class}
              id={id}
              close={close}
            >
              {(Item) => props.children(close, Item)}
            </Panel>
          </Loading>
        )}
      </Show>
    </>
  );
}
