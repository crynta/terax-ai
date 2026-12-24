import type {
  CloseTarget,
  SpaceMeta_Serialize,
  SpaceView_Serialize,
} from "@/core/commands";
import type { TabAgents } from "@/features/tabs";
import { Icon } from "@/ui/Icon";
import { ArrowRight01Icon } from "@hugeicons/core-free-icons";
import {
  createEffect,
  createSignal,
  createUniqueId,
  lazy,
  Loading,
  Show,
} from "solid-js";

const SpaceList = lazy(() => import("./SpaceList"));

export type SpaceSwitcherProps = {
  open: boolean;
  onOpenChange(open: boolean): void;
  spaces: readonly SpaceMeta_Serialize[];
  activeId: string | null;
  activeView?: SpaceView_Serialize;
  root?: string | null;
  agents?: TabAgents;
  shortcut?: string;
  onClose(target: CloseTarget): void;
};

export function SpaceSwitcher(props: SpaceSwitcherProps) {
  const id = createUniqueId();
  const current = () =>
    props.spaces.find((space) => space.id === props.activeId);
  let trigger!: HTMLButtonElement;
  const [expanded, setExpanded] = createSignal<ReadonlySet<string>>(new Set());
  createEffect(
    () => (props.open ? props.activeId : null),
    (activeId) => {
      if (activeId)
        setExpanded((previous) =>
          previous.has(activeId) ? previous : new Set(previous).add(activeId),
        );
    },
  );

  return (
    <div class="relative shrink-0">
      <Show when={current()}>
        <button
          ref={trigger}
          type="button"
          aria-haspopup="dialog"
          aria-expanded={props.open ? "true" : "false"}
          aria-controls={props.open ? id : undefined}
          title={props.shortcut ? `Spaces · ${props.shortcut}` : "Spaces"}
          data-state={props.open ? "open" : "closed"}
          class="flex h-7 shrink-0 items-center gap-2 rounded-md px-2 text-muted-foreground outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring/50 hover:bg-accent hover:text-foreground data-[state=open]:bg-accent data-[state=open]:text-foreground"
          onClick={() => props.onOpenChange(!props.open)}
        >
          <span class="max-w-36 truncate text-xs font-medium">
            {current()?.name}
          </span>
          <Icon
            icon={ArrowRight01Icon}
            size={14}
            strokeWidth={1.75}
            class="shrink-0 opacity-65"
          />
        </button>
        <Show when={props.open}>
          <Loading>
            <SpaceList
              id={id}
              trigger={trigger}
              state={props}
              expanded={expanded}
              toggle={(id) =>
                setExpanded((previous) => {
                  const next = new Set(previous);
                  if (!next.delete(id)) next.add(id);
                  return next;
                })
              }
            />
          </Loading>
        </Show>
      </Show>
    </div>
  );
}
