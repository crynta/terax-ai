import type { Attention_Serialize, Tab_Serialize } from "@/core/commands";
import { useTopic } from "@/core/state";
import { Popover } from "@/ui/Popover";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Notification01Icon } from "@hugeicons/core-free-icons";
import {
  createEffect,
  createSignal,
  lazy,
  onCleanup,
  onSettled,
  Show,
} from "solid-js";

const BellCard = lazy(() => import("./BellCard"));

/** Shorter than this nobody has been away. */
const AWAY_MS = 5 * 6e4;

/** When the person left, and for how long. */
export type Away = { since: number; ms: number };

export type BellProps = {
  /** How many lines need the person. The engine counts them. */
  count: number;
  shortcut?: string;
  tabs?: readonly Tab_Serialize[];
  activeTabId?: number | null;
  onLand(tabId: number, leafId: number): Promise<unknown>;
  onOpenTab(tabId: number): void;
  onOpenFolder?(cwd: string): void;
  /**
   * Receives what the shortcut does: open the list, then its first line. With
   * a session it goes to what that session asks.
   */
  register?(jump: ((session?: string) => void) | undefined): void;
};

export function NotificationBell(props: BellProps) {
  const attention = useTopic("attention") as { value?: Attention_Serialize };
  let button!: HTMLButtonElement;
  /** What the open card does with the shortcut. */
  let go: ((session: string, opened?: boolean) => void) | undefined;
  let wanted: string | undefined;
  const jump = (session = "") => {
    if (go) return go(session);
    wanted = session;
    button.click();
  };
  onSettled(() => {
    props.register?.(jump);
    return () => props.register?.(undefined);
  });

  // The card says what happened meanwhile, whenever it is opened after that.
  const [away, setAway] = createSignal<Away>();
  createEffect(
    () => attention.value?.awaySince,
    (now, since) => {
      if (now !== null || since == null) return;
      const ms = Date.now() - since;
      if (ms >= AWAY_MS) setAway({ since, ms });
    },
  );

  const fresh = () =>
    attention.value?.lines.some(
      ({ group, tabId }) =>
        group === "new" && (tabId == null || tabId !== props.activeTabId),
    );
  const label = () =>
    props.count
      ? `For you, ${props.count} waiting`
      : fresh()
        ? "For you, something new"
        : "For you";
  return (
    <Popover
      label="For you"
      align="end"
      offset={8}
      class="w-[25rem] max-w-[calc(100vw-1rem)] gap-0 overflow-hidden p-0"
      trigger={(trigger) => (
        <Button
          ref={button}
          type="button"
          variant="ghost"
          size="icon"
          class="relative size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
          title={["For you", props.shortcut].filter(Boolean).join(" ")}
          aria-label={label()}
          aria-haspopup="dialog"
          aria-expanded={trigger.open() ? "true" : "false"}
          aria-controls={trigger.open() ? trigger.id : undefined}
          onClick={trigger.toggle}
        >
          <Icon icon={Notification01Icon} size={16} strokeWidth={1.75} />
          <Show
            when={props.count > 0}
            fallback={
              <Show when={fresh()}>
                <span class="absolute top-1 right-1 size-1.5 rounded-full bg-primary" />
              </Show>
            }
          >
            <span class="absolute -top-0.5 -right-0.5 flex h-3.5 min-w-3.5 items-center justify-center rounded-full bg-primary px-0.5 text-[9px] font-semibold leading-none tabular-nums text-primary-foreground">
              {props.count > 99 ? "99+" : props.count}
            </span>
          </Show>
        </Button>
      )}
    >
      {(close) => {
        onCleanup(() => setAway(undefined));
        return (
          <BellCard
            tabs={props.tabs}
            activeTabId={props.activeTabId}
            away={away()}
            onLand={props.onLand}
            onOpenTab={props.onOpenTab}
            onOpenFolder={props.onOpenFolder}
            onClose={close}
            onReady={(next) => {
              go = next;
              if (next && wanted !== undefined) next(wanted, true);
              wanted = undefined;
            }}
          />
        );
      }}
    </Popover>
  );
}
