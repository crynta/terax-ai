import { createRenderEffect, createSignal, onSettled, untrack } from "solid-js";

export type CheckedState = boolean | "indeterminate";

export function createCheckControl<T extends CheckedState>(props: {
  checked?: T;
  defaultChecked?: T;
  onCheckedChange?: (checked: boolean) => void;
}) {
  const initial = untrack(() => props.defaultChecked ?? false);
  const [local, setLocal] = createSignal<CheckedState>(initial);
  const checked = () => props.checked ?? local();
  const [input, setInput] = createSignal<HTMLInputElement>();

  function sync(element: HTMLInputElement, value: CheckedState) {
    element.checked = value === true;
    element.indeterminate = value === "indeterminate";
  }

  createRenderEffect(
    () => ({ element: input(), value: checked() }),
    ({ element, value }) => {
      if (element) sync(element, value);
    },
  );

  onSettled(() => {
    const element = input();
    if (!element) return;
    element.defaultChecked = initial === true;
    sync(element, checked());
    const root = element.getRootNode();
    const reset = (event: Event) => {
      if (event.target !== element.form) return;
      queueMicrotask(() => {
        if (event.defaultPrevented) return;
        if (props.checked === undefined) setLocal(() => initial);
        sync(element, props.checked ?? initial);
      });
    };
    root.addEventListener("reset", reset, true);
    return () => root.removeEventListener("reset", reset, true);
  });

  return {
    checked,
    setInput,
    change(event: Event & { currentTarget: HTMLInputElement }) {
      const element = event.currentTarget;
      const next = element.checked;
      if (props.checked === undefined) setLocal(next);
      else sync(element, props.checked);
      props.onCheckedChange?.(next);
    },
  };
}

export type NativeCheckProps = Omit<
  import("@solidjs/web").JSX.IntrinsicElements["input"],
  "type" | "checked" | "defaultChecked" | "children" | "onChange"
>;
