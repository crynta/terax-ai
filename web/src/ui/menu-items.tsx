import { cn } from "@/core/utils";
import { FileIcon } from "@/ui/FileIcon";
import { Icon } from "@/ui/Icon";
import { MenuScope } from "@/ui/menu-scope";
import { ArrowRight01Icon, Tick02Icon } from "@hugeicons/core-free-icons";
import {
  type Accessor,
  type ComponentProps,
  createUniqueId,
  type Element,
  For,
  Match,
  Show,
  Switch,
  useContext,
} from "solid-js";

type MenuItemProps = {
  onSelect?: () => void;
  disabled?: boolean;
  keepOpen?: boolean;
  checked?: boolean;
  kind?: "checkbox" | "radio";
  shortcut?: string;
  destructive?: boolean;
  label?: string;
  class?: string;
  inset?: boolean;
  children: Element;
};

const itemStyle =
  "group/menu-item relative flex w-full cursor-default items-center gap-2.5 rounded-2xl px-3 py-2 text-left text-sm font-medium outline-hidden select-none focus:bg-accent focus:text-accent-foreground not-data-[variant=destructive]:focus:**:text-accent-foreground data-inset:pl-9.5 data-[variant=destructive]:text-destructive data-[variant=destructive]:focus:bg-destructive/10 data-[variant=destructive]:focus:text-destructive dark:data-[variant=destructive]:focus:bg-destructive/20 data-disabled:pointer-events-none data-disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4 data-[variant=destructive]:*:[svg]:text-destructive";

export function MenuItem(props: MenuItemProps) {
  const scope = useContext(MenuScope);
  return (
    // biome-ignore lint/a11y/useAriaPropsSupportedByRole: aria-checked is set only for checkable roles.
    <button
      type="button"
      role={props.kind ? `menuitem${props.kind}` : "menuitem"}
      data-slot={props.kind ? `menu-${props.kind}-item` : "menu-item"}
      data-menu-text={props.label}
      data-disabled={props.disabled ? "" : undefined}
      data-inset={props.inset ? "" : undefined}
      data-variant={props.destructive ? "destructive" : "default"}
      aria-checked={props.kind ? (props.checked ? "true" : "false") : undefined}
      aria-disabled={props.disabled ? "true" : undefined}
      disabled={props.disabled}
      tabindex={-1}
      class={cn(itemStyle, props.kind && "pr-8", props.class)}
      onClick={() => {
        if (props.disabled) return;
        if (!props.keepOpen) scope?.close();
        props.onSelect?.();
      }}
    >
      {props.children}
      <Show when={props.kind && props.checked}>
        <span
          aria-hidden="true"
          class="pointer-events-none absolute right-2 flex items-center justify-center"
        >
          <Icon icon={Tick02Icon} strokeWidth={2} />
        </span>
      </Show>
      <Show when={props.shortcut}>
        <span
          aria-hidden="true"
          class="ml-auto text-xs tracking-widest text-muted-foreground group-focus/menu-item:text-accent-foreground"
        >
          {props.shortcut}
        </span>
      </Show>
    </button>
  );
}

export function MenuLabel(props: {
  children: Element;
  class?: string;
  inset?: boolean;
}) {
  return (
    <div
      data-slot="menu-label"
      data-inset={props.inset ? "" : undefined}
      class={cn(
        "px-3 py-2.5 text-xs text-muted-foreground data-inset:pl-9.5",
        props.class,
      )}
    >
      {props.children}
    </div>
  );
}

export function MenuSeparator(props: { class?: string }) {
  return (
    <hr
      data-slot="menu-separator"
      class={cn("-mx-1.5 my-1.5 h-px border-0 bg-border/50", props.class)}
    />
  );
}

function MenuSubmenu(props: {
  label: string;
  children: Element;
  icon?: ComponentProps<typeof Icon>["icon"];
  disabled?: boolean;
  class?: string;
}) {
  const scope = useContext(MenuScope);
  const id = createUniqueId();
  let trigger!: HTMLButtonElement;
  const submenu = {
    get trigger() {
      return trigger;
    },
    id,
    children: () => props.children,
  };
  const open = () => scope?.submenu() === submenu;
  return (
    <button
      ref={trigger}
      id={`${id}-trigger`}
      type="button"
      role="menuitem"
      data-slot="menu-sub-trigger"
      data-menu-text={props.label}
      data-disabled={props.disabled ? "" : undefined}
      data-open={open() ? "" : undefined}
      aria-haspopup="menu"
      aria-expanded={open() ? "true" : "false"}
      aria-controls={open() ? id : undefined}
      tabindex={-1}
      disabled={props.disabled}
      class={cn(
        itemStyle,
        "data-open:bg-accent data-open:text-accent-foreground",
        props.class,
      )}
      onClick={() => scope?.openSubmenu(submenu, true)}
      onPointerMove={(event) => {
        if (event.pointerType !== "touch" && !props.disabled)
          scope?.openSubmenu(submenu, false);
      }}
    >
      <Show when={props.icon}>
        {(icon) => <Icon icon={icon()} strokeWidth={1.75} />}
      </Show>
      {props.label}
      <Icon icon={ArrowRight01Icon} strokeWidth={2} class="ml-auto" />
    </button>
  );
}

export type MenuAction = {
  label: string;
  id?: string;
  detail?: string;
  file?: string;
  checked?: boolean;
  keepOpen?: boolean;
  select?: () => void;
  disabled?: boolean;
  icon?: ComponentProps<typeof Icon>["icon"];
  endIcon?: ComponentProps<typeof Icon>["icon"];
  kind?: "separator" | "label" | "checkbox" | "radio";
  shortcut?: string;
  destructive?: boolean;
  submenu?: readonly MenuAction[];
  class?: string;
};

export function MenuActions(props: {
  actions: Accessor<readonly MenuAction[]>;
  itemClass?: string;
}) {
  return (
    <For each={props.actions()} keyed={(action) => action.id ?? action.label}>
      {(action) => (
        <Switch
          fallback={
            <MenuItem
              class={cn(props.itemClass, action().class)}
              label={action().label}
              onSelect={action().select}
              disabled={action().disabled}
              kind={
                action().kind === "checkbox"
                  ? "checkbox"
                  : action().kind === "radio" || action().checked !== undefined
                    ? "radio"
                    : undefined
              }
              checked={action().checked}
              keepOpen={action().keepOpen}
              shortcut={action().shortcut}
              destructive={action().destructive}
            >
              <Show when={action().icon}>
                {(icon) => <Icon icon={icon()} strokeWidth={1.75} />}
              </Show>
              <Show when={action().file}>
                {(file) => (
                  <FileIcon
                    name={file()}
                    class="size-3.5 shrink-0 object-contain"
                  />
                )}
              </Show>
              <span class="flex flex-1 flex-col">
                {action().label}
                <Show when={action().detail}>
                  <span class="text-[10px] italic text-muted-foreground">
                    {action().detail}
                  </span>
                </Show>
              </span>
              <Show when={action().endIcon}>
                {(icon) => (
                  <Icon class="ml-auto" icon={icon()} strokeWidth={1.75} />
                )}
              </Show>
            </MenuItem>
          }
        >
          <Match when={action().kind === "separator"}>
            <MenuSeparator class={action().class} />
          </Match>
          <Match when={action().kind === "label"}>
            <MenuLabel class={action().class}>{action().label}</MenuLabel>
          </Match>
          <Match when={action().submenu}>
            <MenuSubmenu
              label={action().label}
              icon={action().icon}
              disabled={action().disabled}
              class={cn(props.itemClass, action().class)}
            >
              <MenuActions
                actions={() => action().submenu ?? []}
                itemClass={props.itemClass}
              />
            </MenuSubmenu>
          </Match>
        </Switch>
      )}
    </For>
  );
}
