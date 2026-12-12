import {
  type AgentEntity,
  type AgentNotification,
  type AgentState,
  type AgentsSummary,
  commands,
} from "@/core/commands";
import { AgentPermission } from "@/features/agents";
import { AgentAlerts } from "@/features/header/AgentAlerts";
import { AgentMark } from "@/features/header/AgentMark";
import { Popover } from "@/ui/Popover";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import {
  CheckmarkCircle02Icon,
  Notification01Icon,
} from "@hugeicons/core-free-icons";
import { displayAgent } from "@/features/agents";
import { createMemo, For, Show } from "solid-js";

const label = "Agent notifications";
const rowClass =
  "flex w-full items-center gap-2.5 rounded-lg px-2 py-2 text-left transition-colors hover:bg-accent";
const notificationLabels = {
  attention: "needs input",
  finished: "finished",
  error: "failed",
};

const statusLabels: Record<AgentState, string> = {
  starting: "starting",
  working: "working",
  "needs-input": "waiting",
  "needs-approval": "waiting",
  done: "finished",
  error: "failed",
  idle: "idle",
  exited: "exited",
};

function relativeTime(at: number): string {
  const seconds = Math.floor((Date.now() - at) / 1000);
  if (seconds < 60) return "just now";
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${hours}h ago` : `${Math.floor(hours / 24)}d ago`;
}

export function NotificationBell(props: {
  summary?: AgentsSummary;
  entities?: readonly AgentEntity[];
  onActivate: (tabId: number, leafId: number) => void;
  onActivateLocal: () => void;
}) {
  const active = createMemo(
    () =>
      props.entities?.filter(
        ({ session }) => session && session.state !== "exited",
      ) ?? [],
  );
  const badge = () => props.summary?.badge ?? 0;
  const activeCount = () => props.summary?.activeCount ?? 0;
  const history = () => props.summary?.history ?? [];
  const acknowledge = (kind: "read-history" | "clear-history") => {
    void commands.agentAcknowledge({ kind }).catch(console.error);
  };

  const activate = (item: AgentNotification, close: () => void) => {
    close();
    if (item.source === "local") props.onActivateLocal();
    else if (item.tabId != null) props.onActivate(item.tabId, item.leafId);
  };

  return (
    <Popover
      label={label}
      align="end"
      offset={8}
      class="w-80 gap-0.5 overflow-hidden p-0"
      onOpen={() => acknowledge("read-history")}
      trigger={(trigger) => (
        <Button
          type="button"
          variant="ghost"
          size="icon"
          class="relative size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
          title={label}
          aria-label={label}
          aria-haspopup="dialog"
          aria-expanded={trigger.open() ? "true" : "false"}
          aria-controls={trigger.open() ? trigger.id : undefined}
          onClick={trigger.toggle}
        >
          <Icon icon={Notification01Icon} size={16} strokeWidth={1.75} />
          <Show when={badge() > 0}>
            <span class="absolute -top-0.5 -right-0.5 flex h-3.5 min-w-3.5 items-center justify-center rounded-full bg-primary px-0.5 text-[9px] font-semibold leading-none text-primary-foreground">
              {badge() > 9 ? "9+" : badge()}
            </span>
          </Show>
        </Button>
      )}
    >
      {(close) => (
        <>
          <div class="flex h-10 items-center gap-2 px-3 pt-0.5">
            <span class="flex gap-1 text-[13px] text-foreground">
              Notifications
            </span>
            <div class="ml-auto flex items-center gap-2">
              <Show when={activeCount() > 0}>
                <span class="rounded-full bg-accent px-1.5 py-0.5 text-[10px] font-medium tabular-nums text-muted-foreground">
                  {activeCount()} active
                </span>
              </Show>
              <Show when={history().length}>
                <button
                  type="button"
                  class="rounded-md px-1.5 py-0.5 text-[11px] text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
                  onClick={() => acknowledge("clear-history")}
                >
                  Clear
                </button>
              </Show>
            </div>
          </div>
          <Show
            when={active().length || props.summary?.local || history().length}
            fallback={
              <div class="border-t border-border/60 px-3 py-5 text-center text-xs leading-relaxed text-muted-foreground">
                No agent activity yet.
                <br />
                Run the Terax agent or a coding agent to track it here.
              </div>
            }
          >
            <div class="max-h-80 overflow-y-auto border-t border-border/60 p-1">
              <Show when={props.summary?.local}>
                {(status) => (
                  <StatusRow
                    agent="Terax"
                    state={status() === "waiting" ? "needs-input" : "working"}
                    onClick={() => {
                      close();
                      props.onActivateLocal();
                    }}
                  />
                )}
              </Show>
              <For each={active()} keyed={(entity) => entity.session?.ptyId}>
                {(entity) => (
                  <Show when={entity().session}>
                    {(session) => (
                      <>
                        <StatusRow
                          agent={session().agent}
                          state={session().state}
                          disabled={
                            entity().tabId == null || entity().leafId == null
                          }
                          onClick={() => {
                            const { tabId, leafId } = entity();
                            if (tabId == null || leafId == null) return;
                            close();
                            props.onActivate(tabId, leafId);
                          }}
                        />
                        <For
                          each={session().pendingPermissions}
                          keyed={(permission) =>
                            permission.requestId ??
                            JSON.stringify([
                              permission.at,
                              permission.tool,
                              permission.inputPreview,
                            ])
                          }
                        >
                          {(permission) => (
                            <AgentPermission permission={permission()} />
                          )}
                        </For>
                      </>
                    )}
                  </Show>
                )}
              </For>
              <Show
                when={
                  (active().length || props.summary?.local) && history().length
                }
              >
                <div class="mx-2 my-1 h-px bg-border/50" />
              </Show>
              <For each={history()} keyed={(item) => item.id}>
                {(item) => (
                  <button
                    type="button"
                    class={rowClass}
                    disabled={
                      item().source === "terminal" && item().tabId == null
                    }
                    onClick={() => activate(item(), close)}
                  >
                    <span class="flex w-4 shrink-0 items-center justify-center">
                      <Show
                        when={item().kind === "finished"}
                        fallback={
                          <span
                            class={`size-1.5 rounded-full ${item().kind === "error" ? "bg-destructive" : "bg-primary"}`}
                          />
                        }
                      >
                        <Icon
                          icon={CheckmarkCircle02Icon}
                          size={15}
                          strokeWidth={1.75}
                          class="text-muted-foreground"
                        />
                      </Show>
                    </span>
                    <span class="min-w-0 flex-1 truncate text-sm text-foreground">
                      {displayAgent(item().agent)}{" "}
                      <span class="text-muted-foreground">
                        {notificationLabels[item().kind]}
                      </span>
                    </span>
                    <span class="shrink-0 text-[10px] tabular-nums text-muted-foreground">
                      {relativeTime(item().at)}
                    </span>
                  </button>
                )}
              </For>
            </div>
          </Show>
          <AgentAlerts />
        </>
      )}
    </Popover>
  );
}

function StatusRow(props: {
  agent: string;
  state: AgentState;
  disabled?: boolean;
  onClick: () => void;
}) {
  const waiting = () =>
    props.state === "needs-input" || props.state === "needs-approval";
  return (
    <button
      type="button"
      class={rowClass}
      disabled={props.disabled}
      aria-label={`${displayAgent(props.agent)} ${statusLabels[props.state]}`}
      onClick={() => props.onClick()}
    >
      <AgentMark agent={props.agent} size={16} />
      <span class="flex-1 truncate text-sm text-foreground">
        {displayAgent(props.agent)}
      </span>
      <span
        class={`flex items-center gap-1.5 text-xs ${waiting() ? "font-medium text-primary" : "text-muted-foreground"}`}
      >
        <Show when={waiting()}>
          <span class="size-1.5 rounded-full bg-primary" />
        </Show>
        {statusLabels[props.state]}
      </span>
    </button>
  );
}
