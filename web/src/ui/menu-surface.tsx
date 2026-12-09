import { cn } from "@/core/utils";
import { FileIcon } from "@/ui/FileIcon";
import { Icon } from "@/ui/Icon";
import { Tick02Icon } from "@hugeicons/core-free-icons";
import * as Context from "@kobalte/core/context-menu";
import * as Dropdown from "@kobalte/core/dropdown-menu";
import { usePopperContext } from "@kobalte/core/popper";
import type { ComponentProps } from "@solidjs/web";
import {
  createSignal,
  type Element,
  For,
  onCleanup,
  Show,
  untrack,
} from "solid-js";

export type MenuAction =
  | { kind: "separator"; id: string }
  | {
      kind: "group";
      label: string;
      detail?: string;
      items?: readonly MenuAction[];
    }
  | {
      kind?: "item";
      label: string;
      id?: string;
      detail?: string;
      shortcut?: string;
      file?: string;
      checked?: boolean;
      keepOpen?: boolean;
      destructive?: boolean;
      class?: string;
      disabled?: boolean;
      icon?: ComponentProps<typeof Icon>["icon"];
      trailingIcon?: ComponentProps<typeof Icon>["icon"];
      select(): void;
    };

const surface =
  "z-50 max-h-(--kb-popper-content-available-height) min-w-48 origin-(--kb-popper-content-transform-origin) overflow-x-hidden overflow-y-auto rounded-3xl bg-popover p-1.5 text-popover-foreground shadow-lg ring-1 ring-foreground/5 duration-100 dark:ring-foreground/10 data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2 data-expanded:animate-in data-expanded:fade-in-0 data-expanded:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95";
const row =
  "group relative flex cursor-default items-center gap-2.5 rounded-2xl px-3 py-2 text-sm font-medium outline-hidden select-none focus:bg-accent focus:text-accent-foreground focus:*:[svg]:text-accent-foreground data-[variant=destructive]:*:[svg]:text-destructive data-[variant=destructive]:text-destructive data-[variant=destructive]:focus:bg-destructive/10 data-[variant=destructive]:focus:text-destructive dark:data-[variant=destructive]:focus:bg-destructive/20 data-disabled:pointer-events-none data-disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4";

function itemKey(item: MenuAction) {
  return item.kind === "separator"
    ? item.id
    : item.kind === "group"
      ? item.label
      : (item.id ?? item.label);
}

function Rows(props: {
  contextual: boolean;
  actions: readonly MenuAction[];
  itemClass?: string;
  onSelect(action: () => void): void;
}) {
  return (
    <For each={props.actions} keyed={itemKey}>
      {(action) => {
        const item = () => action() as Extract<MenuAction, { kind?: "item" }>;
        const group = () => action() as Extract<MenuAction, { kind: "group" }>;
        const select = () => {
          if (item().keepOpen) item().select();
          else props.onSelect(item().select);
        };
        const label = () => (
          <>
            <Show when={item().icon}>
              {(icon) => <Icon icon={icon()} size={14} strokeWidth={1.75} />}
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
              <Dropdown.ItemLabel as="span">{item().label}</Dropdown.ItemLabel>
              <Show when={item().detail}>
                <Dropdown.ItemDescription
                  as="span"
                  class="text-[10px] italic text-muted-foreground"
                >
                  {item().detail}
                </Dropdown.ItemDescription>
              </Show>
            </span>
            <Show when={item().trailingIcon}>
              {(icon) => (
                <Icon
                  icon={icon()}
                  class="text-muted-foreground"
                  size={14}
                  strokeWidth={1.75}
                />
              )}
            </Show>
            <Show when={item().shortcut}>
              <span
                class={cn(
                  "ml-auto text-xs text-muted-foreground",
                  props.contextual &&
                    "tracking-widest group-focus:text-accent-foreground",
                )}
              >
                {item().shortcut}
              </span>
            </Show>
          </>
        );
        return (
          <Show
            when={action().kind !== "separator"}
            fallback={
              <Dropdown.Separator class="-mx-1.5 my-1.5 h-px bg-border/50" />
            }
          >
            <Show
              when={action().kind !== "group"}
              fallback={
                <Dropdown.Group>
                  <Dropdown.GroupLabel class="px-3 py-2 text-[10.5px] font-semibold uppercase tracking-[0.12em] text-muted-foreground/85">
                    {group().label}
                    <Show when={group().detail}>
                      <span class="block normal-case tracking-normal">
                        {group().detail}
                      </span>
                    </Show>
                  </Dropdown.GroupLabel>
                  <Rows
                    contextual={props.contextual}
                    actions={group().items ?? []}
                    itemClass={props.itemClass}
                    onSelect={props.onSelect}
                  />
                </Dropdown.Group>
              }
            >
              <Show
                when={item().checked !== undefined}
                fallback={
                  <Dropdown.Item
                    class={cn(row, props.itemClass, item().class)}
                    data-variant={
                      item().destructive ? "destructive" : undefined
                    }
                    textValue={item().label}
                    disabled={item().disabled}
                    closeOnSelect={false}
                    onSelect={select}
                  >
                    {label()}
                  </Dropdown.Item>
                }
              >
                <Dropdown.RadioItem
                  value={itemKey(item())}
                  class={cn(row, props.itemClass, item().class)}
                  textValue={item().label}
                  disabled={item().disabled}
                  closeOnSelect={false}
                  onSelect={select}
                >
                  {label()}
                  <Dropdown.ItemIndicator as="span" class="ml-auto">
                    <Icon icon={Tick02Icon} class="size-3.5 text-primary" />
                  </Dropdown.ItemIndicator>
                </Dropdown.RadioItem>
              </Show>
            </Show>
          </Show>
        );
      }}
    </For>
  );
}

function PlacedContent(props: {
  contextual: boolean;
  label: string;
  class: string;
  onCloseAutoFocus(event: Event): void;
  children: Element;
}) {
  const popper = usePopperContext();
  const Content = untrack(() => props.contextual)
    ? Context.Content
    : Dropdown.Content;
  return (
    <Content
      aria-label={props.label}
      aria-orientation="vertical"
      class={props.class}
      onCloseAutoFocus={props.onCloseAutoFocus}
      data-side={popper.currentPlacement().split("-")[0]}
    >
      {props.children}
    </Content>
  );
}

export function MenuSurface(props: {
  position: { x: number; y: number } | { anchor: HTMLElement; offset?: number };
  label: string;
  actions: () => readonly MenuAction[];
  contextual?: boolean;
  class?: string;
  itemClass?: string;
  onClose(): void;
}) {
  const [open, setOpen] = createSignal(true);
  const position = untrack(() => props.position);
  const contextual = untrack(() => props.contextual) ?? "x" in position;
  const Root = contextual ? Context.Root : Dropdown.Root;
  const placement = "x" in position ? "right-start" : "bottom-start";
  const gutter = "anchor" in position ? (position.offset ?? 4) : 2;
  const checkedKey = () => {
    const items = props
      .actions()
      .flatMap((action) =>
        action.kind === "group" ? (action.items ?? []) : [action],
      );
    const item = items.find(
      (action) =>
        action.kind !== "group" &&
        action.kind !== "separator" &&
        action.checked,
    );
    return item ? itemKey(item) : "";
  };
  let mounted = true;
  onCleanup(() => {
    mounted = false;
  });
  let selection: (() => void) | undefined;
  const close = () => setOpen(false);
  return (
    <Root
      open={open()}
      onOpenChange={setOpen}
      modal
      fitViewport
      getAnchorRect={() => {
        return "anchor" in position
          ? position.anchor.getBoundingClientRect()
          : position;
      }}
      gutter={gutter}
      placement={placement}
    >
      <Dropdown.Portal>
        <PlacedContent
          contextual={contextual}
          label={props.label}
          class={cn(
            surface,
            !contextual &&
              "w-(--kb-popper-anchor-width) data-closed:overflow-hidden",
            props.class,
          )}
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            if (!mounted || open()) return;
            props.onClose();
            selection?.();
          }}
        >
          <Dropdown.RadioGroup value={checkedKey()}>
            <Rows
              contextual={contextual}
              actions={props.actions()}
              itemClass={props.itemClass}
              onSelect={(action) => {
                selection = action;
                close();
              }}
            />
          </Dropdown.RadioGroup>
        </PlacedContent>
      </Dropdown.Portal>
    </Root>
  );
}
