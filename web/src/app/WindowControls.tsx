import { reportError } from "@/app/close";
import { Icon } from "@/ui/Icon";
import {
  Cancel01Icon,
  Copy01Icon,
  MinusSignIcon,
  SquareIcon,
} from "@hugeicons/core-free-icons";
import { USE_CUSTOM_WINDOW_CONTROLS } from "@/core/platform";
import { cn } from "@/core/utils";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { createEffect, createSignal, type Element, Show } from "solid-js";

export function WindowControls(props: { closeOnly?: boolean }) {
  if (!USE_CUSTOM_WINDOW_CONTROLS) return null;

  const window = getCurrentWindow();
  const [maximized, setMaximized] = createSignal(false);

  createEffect(
    () => !props.closeOnly,
    (showMaximize) => {
      if (!showMaximize) return;
      let active = true;
      let unlisten: (() => void) | undefined;
      let version = 0;

      const update = () => {
        const request = ++version;
        void window
          .isMaximized()
          .then((value) => {
            if (active && request === version) setMaximized(value);
          })
          .catch(console.error);
      };

      update();
      void window
        .onResized(update)
        .then((dispose) => {
          if (active) unlisten = dispose;
          else dispose();
        })
        .catch(console.error);

      return () => {
        active = false;
        unlisten?.();
      };
    },
  );

  return (
    <div class="flex h-full shrink-0 items-center gap-0.5 pr-1">
      <Show when={!props.closeOnly}>
        <Control
          ariaLabel="Minimize"
          onClick={() => void window.minimize().catch(reportError)}
        >
          <Icon icon={MinusSignIcon} size={12} strokeWidth={2} />
        </Control>
        <Control
          ariaLabel={maximized() ? "Restore" : "Maximize"}
          onClick={() => void window.toggleMaximize().catch(reportError)}
        >
          <Icon
            icon={maximized() ? Copy01Icon : SquareIcon}
            size={12}
            strokeWidth={2}
          />
        </Control>
      </Show>
      <Control
        ariaLabel="Close"
        onClick={() => void window.close().catch(reportError)}
        danger
      >
        <Icon icon={Cancel01Icon} size={14} strokeWidth={2} />
      </Control>
    </div>
  );
}

function Control(props: {
  ariaLabel: string;
  onClick: () => void;
  children: Element;
  danger?: boolean;
}) {
  return (
    <button
      type="button"
      aria-label={props.ariaLabel}
      title={props.ariaLabel}
      onClick={props.onClick}
      class={cn(
        "grid size-7 place-items-center rounded-md text-muted-foreground transition-colors",
        props.danger
          ? "hover:bg-destructive/15 hover:text-destructive"
          : "hover:bg-accent hover:text-foreground",
      )}
    >
      {props.children}
    </button>
  );
}
