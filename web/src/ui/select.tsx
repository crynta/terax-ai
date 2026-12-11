import { cn } from "@/core/utils";
import { Icon } from "@/ui/Icon";
import { UnfoldMoreIcon } from "@hugeicons/core-free-icons";
import {
  createMemo,
  createSignal,
  createUniqueId,
  lazy,
  Loading,
  Show,
} from "solid-js";

const SelectSurface = lazy(() => import("@/ui/select-surface"), {
  export: "SelectSurface",
});

export type SelectOption<T> = {
  value: T;
  label: string;
  disabled?: boolean;
  separatorBefore?: boolean;
};

function keyFor(value: string | number) {
  return `${typeof value}:${value}`;
}

export function Select<T extends string | number>(props: {
  label: string;
  value: T;
  options: readonly SelectOption<T>[];
  onChange: (value: T) => void;
  class?: string;
  itemClass?: string;
}) {
  const id = createUniqueId();
  let anchor!: HTMLButtonElement;
  const [open, setOpen] = createSignal(false);
  const selected = () =>
    props.options.find(({ value }) => value === props.value) ?? {
      value: props.value,
      label: String(props.value),
    };
  const options = createMemo(() => {
    const choices = props.options.map((option) => ({
      ...option,
      value: keyFor(option.value),
    }));
    const current = selected();
    if (!choices.some(({ value }) => value === keyFor(current.value))) {
      choices.unshift({ ...current, value: keyFor(current.value) });
    }
    return choices;
  });
  const selectedOption = () => ({ ...selected(), value: keyFor(props.value) });
  return (
    <>
      <button
        ref={anchor}
        type="button"
        aria-label={`${props.label} ${selected().label}`}
        aria-haspopup="listbox"
        aria-expanded={open() ? "true" : "false"}
        aria-controls={open() ? id : undefined}
        data-slot="select-trigger"
        class={cn(
          "flex h-8 w-fit shrink-0 items-center justify-between gap-1.5 rounded-3xl border border-transparent bg-input/50 px-3 py-2 text-sm whitespace-nowrap transition-[color,box-shadow,background-color] outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/30 disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:border-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/20 dark:aria-invalid:border-destructive/50 dark:aria-invalid:ring-destructive/40",
          props.class,
        )}
        onClick={() => setOpen(!open())}
        onKeyDown={(event) => {
          if (event.key === "Escape" && open()) {
            event.preventDefault();
            setOpen(false);
          } else if (
            ["Enter", " ", "ArrowDown", "ArrowUp"].includes(event.key)
          ) {
            event.preventDefault();
            setOpen(true);
          }
        }}
      >
        <span data-slot="select-value" class="min-w-0 truncate">
          {selected().label}
        </span>
        <Icon
          icon={UnfoldMoreIcon}
          size={16}
          strokeWidth={2}
          class="pointer-events-none shrink-0 text-muted-foreground"
        />
      </button>
      <Show when={open()}>
        <Loading>
          <SelectSurface
            id={id}
            label={props.label}
            anchor={anchor}
            itemClass={props.itemClass}
            options={options()}
            selected={selectedOption()}
            onClose={() => setOpen(false)}
            onChange={(key) => {
              const option = props.options.find(
                ({ value }) => keyFor(value) === key,
              );
              if (option) props.onChange(option.value);
            }}
          />
        </Loading>
      </Show>
    </>
  );
}
