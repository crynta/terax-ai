import { FileIcon } from "@/ui/FileIcon";
import { Icon } from "@/ui/Icon";
import { Tick02Icon } from "@hugeicons/core-free-icons";
import { type ComponentProps, Portal } from "@solidjs/web";
import { type Accessor, For, onSettled, Show } from "solid-js";

export type MenuAction = {
  label: string;
  id?: string;
  detail?: string;
  file?: string;
  checked?: boolean;
  keepOpen?: boolean;
  select(): void;
  disabled?: boolean;
  icon?: ComponentProps<typeof Icon>["icon"];
};

export function Menu(props: {
  x: number;
  y: number;
  actions: Accessor<readonly MenuAction[]>;
  onClose(): void;
}) {
  let menu!: HTMLDivElement;
  onSettled(() => {
    const { width, height } = menu.getBoundingClientRect();
    menu.style.left = `${Math.max(4, Math.min(props.x, window.innerWidth - width - 4))}px`;
    menu.style.top = `${Math.max(4, Math.min(props.y, window.innerHeight - height - 4))}px`;
    menu.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
    const dismiss = (event: PointerEvent) => {
      if (event.target instanceof Node && !menu.contains(event.target))
        props.onClose();
    };
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  });
  return (
    <Portal>
      <div
        ref={menu}
        role="menu"
        tabindex={-1}
        class="fixed z-50 min-w-32 max-h-[70vh] overflow-y-auto rounded-xl border border-border/40 bg-popover p-1 text-popover-foreground shadow-lg"
        onKeyDown={(event) => {
          const items = Array.from(
            menu.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"),
          );
          const index = items.indexOf(
            document.activeElement as HTMLButtonElement,
          );
          const key = event.key;
          if (key === "Escape" || key === "Tab") props.onClose();
          else if (
            key === "ArrowDown" ||
            key === "ArrowUp" ||
            key === "Home" ||
            key === "End"
          ) {
            event.preventDefault();
            const next =
              key === "Home"
                ? 0
                : key === "End"
                  ? items.length - 1
                  : index + (key === "ArrowDown" ? 1 : -1);
            items[(next + items.length) % items.length]?.focus();
          } else return;
          if (key !== "Tab") {
            event.preventDefault();
            event.stopPropagation();
          }
        }}
      >
        <For
          each={props.actions()}
          keyed={(action) => action.id ?? action.label}
        >
          {(item) => (
            // biome-ignore lint/a11y/useAriaPropsSupportedByRole: Only menuitemradio items supply aria-checked.
            <button
              role={item().checked === undefined ? "menuitem" : "menuitemradio"}
              type="button"
              disabled={item().disabled}
              aria-checked={
                item().checked === undefined
                  ? undefined
                  : item().checked
                    ? "true"
                    : "false"
              }
              class="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs outline-none hover:bg-accent focus:bg-accent disabled:opacity-50"
              onClick={() => {
                if (!item().keepOpen) props.onClose();
                item().select();
              }}
            >
              <Show when={item().icon}>
                {(icon) => (
                  <Icon
                    class="shrink-0"
                    icon={icon()}
                    size={14}
                    strokeWidth={1.75}
                  />
                )}
              </Show>
              <Show when={item().file}>
                {(file) => (
                  <FileIcon
                    name={file()}
                    class="size-3.5 shrink-0 object-contain"
                  />
                )}
              </Show>
              <span class="flex flex-1 flex-col">
                {item().label}
                <Show when={item().detail}>
                  <span class="text-[10px] italic text-muted-foreground">
                    {item().detail}
                  </span>
                </Show>
              </span>
              <Show when={item().checked}>
                <Icon icon={Tick02Icon} class="size-3.5 text-primary" />
              </Show>
            </button>
          )}
        </For>
      </div>
    </Portal>
  );
}
