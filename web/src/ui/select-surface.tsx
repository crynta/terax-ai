import { cn } from "@/core/utils";
import { Icon } from "@/ui/Icon";
import { Tick02Icon } from "@hugeicons/core-free-icons";
import * as SelectPrimitive from "@kobalte/core/select";
import type { SelectOption } from "@/ui/select";

export function SelectSurface(props: {
  id: string;
  label: string;
  options: SelectOption<string>[];
  selected: SelectOption<string>;
  itemClass?: string;
  anchor: HTMLButtonElement;
  onClose: () => void;
  onChange: (value: string) => void;
}) {
  return (
    <SelectPrimitive.Root<SelectOption<string>>
      data-slot="select"
      open
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      getAnchorRect={() => props.anchor.getBoundingClientRect()}
      options={props.options}
      value={props.selected}
      optionValue="value"
      optionTextValue="label"
      optionDisabled={(option) => option.disabled ?? false}
      onChange={(option) => {
        if (option) props.onChange(option.value);
      }}
      allowDuplicateSelectionEvents={false}
      disallowEmptySelection
      modal
      placement="bottom"
      gutter={4}
      sameWidth={false}
      fitViewport
      itemComponent={(item) => (
        <SelectPrimitive.Item
          data-slot="select-item"
          item={item.item}
          class={cn(
            "relative flex w-full cursor-default items-center gap-2.5 rounded-2xl py-2 pr-8 pl-3 text-sm font-medium outline-hidden select-none focus:bg-accent focus:text-accent-foreground data-highlighted:bg-accent data-highlighted:text-accent-foreground data-disabled:pointer-events-none data-disabled:opacity-50",
            item.item.rawValue.separatorBefore &&
              "mt-3 before:pointer-events-none before:absolute before:inset-x-[-6px] before:-top-1.5 before:h-px before:bg-border",
            props.itemClass,
          )}
        >
          <SelectPrimitive.ItemIndicator class="pointer-events-none absolute right-2 flex size-4 items-center justify-center">
            <Icon icon={Tick02Icon} size={16} strokeWidth={2} />
          </SelectPrimitive.ItemIndicator>
          <SelectPrimitive.ItemLabel class="min-w-0 truncate">
            {item.item.rawValue.label}
          </SelectPrimitive.ItemLabel>
        </SelectPrimitive.Item>
      )}
    >
      <SelectPrimitive.Portal>
        <SelectPrimitive.Content
          data-slot="select-content"
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            props.anchor.focus({ preventScroll: true });
          }}
          class="relative z-50 max-w-(--kb-popper-content-available-width) min-w-36 origin-(--kb-select-content-transform-origin) overflow-hidden rounded-3xl bg-popover text-popover-foreground shadow-lg ring-1 ring-foreground/5 duration-100 dark:ring-foreground/10 data-expanded:animate-in data-expanded:fade-in-0 data-expanded:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95"
        >
          <SelectPrimitive.Listbox
            id={props.id}
            aria-label={props.label}
            class="max-h-(--kb-popper-content-available-height) overflow-x-hidden overflow-y-auto overscroll-contain p-1.5 outline-none"
          />
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  );
}
