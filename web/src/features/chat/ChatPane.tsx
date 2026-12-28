import type {
  Attachment,
  QueuedEdit_Serialize,
  SessionList_Serialize,
  Settings_Serialize,
  StartTurn_Deserialize,
  Value,
  WorkspaceEnv,
} from "@/core/commands";
import { cn } from "@/core/utils";
import {
  endpointContextLimit,
  getModelContextLimit,
  type ProviderId,
} from "@/features/chat/config";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { MenuItem, MenuLabel, MenuSeparator } from "@/ui/menu-items";
import { DropdownMenu } from "@/ui/menu-popup";
import { Popover } from "@/ui/Popover";
import {
  AbsoluteIcon,
  Add01Icon,
  ArrowDown01Icon,
  Cancel01Icon,
  CodeIcon,
  Delete02Icon,
  Edit02Icon,
  PaintBrush04Icon,
  PencilEdit02Icon,
  Settings01Icon,
  ShieldUserIcon,
  SparklesIcon,
  Tick02Icon,
} from "@hugeicons/core-free-icons";
import { Portal } from "@solidjs/web";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onCleanup,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import { ChatComposer, type Draft } from "./ChatComposer";
import { ChatContext } from "./ChatContext";
import type { InsertCommand } from "./ChatMarkdown";
import { ChatMessages } from "./ChatMessages";
import { ReviewPlan } from "./ReviewPlan";
import { type ChatClient, chatClient } from "./runtime";
import { TodoStrip } from "./TodoStrip";
import {
  type ChatMessage,
  lastIndex,
  messagesFromHistory,
  readTurn,
  record,
  string,
  type TurnView,
} from "./turnView";

export interface ChatPaneProps {
  client?: ChatClient;
  visible?: boolean;
  settings?: Settings_Serialize;
  cwd?: string | null;
  workspaceRoot?: string | null;
  workspace?: WorkspaceEnv | null;
  activeFile?: string | null;
  terminalPrivate?: boolean;
  selection?: Extract<Attachment, { kind: "selection" }>;
  onSelectionConsumed?: () => void;
  attachmentPath?: string;
  onAttachmentConsumed?: () => void;
  /** No provider is set up, so there is nobody to ask yet. */
  connect?: boolean;
  providerAvailable?: (provider: ProviderId) => boolean;
  onAgentStatus?: (
    state: { label: string; error?: boolean } | undefined,
  ) => void;
  onApprovalPending?: () => void;
  onClose: () => void;
  onOpenSettings: (section?: "models" | "assistant") => void;
  onRunInTerminal?: InsertCommand;
  onReviewEdit?: (
    sessionId: string,
    edit: QueuedEdit_Serialize,
  ) => Promise<void>;
}

const profileIcons = {
  coder: CodeIcon,
  architect: AbsoluteIcon,
  reviewer: PencilEdit02Icon,
  security: ShieldUserIcon,
  designer: PaintBrush04Icon,
  spark: SparklesIcon,
};

interface ProfileChoice {
  id: string;
  name: string;
  description?: string;
  icon: keyof typeof profileIcons;
  builtIn: boolean;
}

function sameIds(left?: string[], right?: string[]) {
  return (
    left !== undefined &&
    right !== undefined &&
    left.length === right.length &&
    left.every((id, index) => id === right[index])
  );
}

function message(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

function getLastUser(history: ChatMessage[]) {
  return history[lastIndex(history, (item) => item.role === "user")];
}

function emptyDraft(): Draft {
  return { text: "", attachments: [], paths: [] };
}

export default function ChatPane(props: ChatPaneProps) {
  const client = () => props.client ?? chatClient;
  const contextHost = document.createElement("div");
  const [sessions, setSessions] = createSignal<SessionList_Serialize>();
  const [sessionId, setSessionId] = createSignal<string>();
  const [profiles, setProfiles] = createSignal<ProfileChoice[]>([]);
  const activeProfile = () =>
    profiles().find((item) => item.id === profileId());
  const managedGroups = [true, false];
  const [profileId, setProfileId] = createSignal("");
  const [profilePending, setProfilePending] = createSignal(false);
  const [error, setError] = createSignal<string>();
  const [pendingSessions, setPendingSessions] = createSignal<
    ReadonlySet<string>
  >(new Set());
  const [lastSettled, setLastSettled] = createSignal<{ sessionId: string }>();
  const [changingSession, setChangingSession] = createSignal(false);
  const [draft, setDraft] = createSignal<Draft>(emptyDraft());
  const [planMode, setPlanMode] = createSignal(false);
  const [approvalSession, setApprovalSession] = createSignal<string>();
  const [viewStatus, setViewStatus] = createSignal<{
    label: string;
    error?: boolean;
  }>();
  const lastApproval = new Map<string, string>();
  const watchApproval = (id: string, approval: string) => {
    if (lastApproval.get(id) === approval) return;
    lastApproval.set(id, approval);
    setApprovalSession(id);
    props.onApprovalPending?.();
  };
  let changing = false;
  let disposed = false;
  let listLoad = 0;
  let profileLoad = 0;
  let savingProfile = false;
  onCleanup(() => {
    disposed = true;
    props.onAgentStatus?.(undefined);
  });

  const failed = (error: unknown) => {
    if (!disposed) setError(message(error));
  };

  const refreshSessions = async () => {
    const load = ++listLoad;
    const result = await client().aiSessionList();
    if (disposed || load !== listLoad) return;
    setSessions(result);
    if (!sessionId()) {
      const initial =
        result.sessions.find((session) => session.id === result.activeId)?.id ??
        result.sessions[0]?.id;
      if (initial) setSessionId(initial);
      else if (!changing) await newSession(true);
    }
    return result;
  };

  const refreshProfiles = async () => {
    const load = ++profileLoad;
    const result = await client().aiProfilesLoad();
    if (disposed || load !== profileLoad) return;
    const options = managedGroups.flatMap((builtIn) =>
      (builtIn ? result.builtin : result.custom).flatMap((entry) => {
        const profile = record(entry);
        const id = string(profile?.id);
        const name = string(profile?.name);
        const icon = string(profile?.icon);
        if (!id || !name) return [];
        return [
          {
            id,
            name,
            description: string(profile?.description),
            icon:
              icon && Object.hasOwn(profileIcons, icon)
                ? (icon as ProfileChoice["icon"])
                : ("spark" as const),
            builtIn,
          },
        ];
      }),
    );
    setProfiles(options);
    setProfileId(result.activeId);
  };

  createEffect(
    () => props.visible !== false,
    (visible) => {
      if (!visible) return;
      void refreshSessions().catch(failed);
      void refreshProfiles().catch(failed);
      let stop: (() => void) | undefined;
      let hidden = false;
      void client()
        .watchProfiles?.(() => {
          if (!hidden) void refreshProfiles().catch(failed);
        })
        .then((unlisten) => {
          if (hidden) unlisten();
          else stop = unlisten;
        })
        .catch((error: unknown) => {
          if (!hidden) failed(error);
        });
      return () => {
        hidden = true;
        stop?.();
      };
    },
  );

  const switchSession = async (id: string) => {
    if (changing || id === untrack(sessionId)) return;
    changing = true;
    setChangingSession(true);
    try {
      await client().aiSessionSetActive(id);
      if (!disposed) setSessionId(id);
    } catch (error) {
      failed(error);
    } finally {
      changing = false;
      if (!disposed) setChangingSession(false);
    }
  };

  createEffect(
    () => ({
      id: approvalSession(),
      busy: changingSession(),
    }),
    ({ id, busy }) => {
      if (!id || busy) return;
      setApprovalSession(undefined);
      void switchSession(id);
    },
  );

  const backgroundSessions = createMemo(() =>
    props.onApprovalPending
      ? [...pendingSessions()].filter((id) => id !== sessionId())
      : [],
  );
  createEffect(
    () =>
      viewStatus() ??
      (backgroundSessions().length ? { label: "Working…" } : undefined),
    (status) => {
      props.onAgentStatus?.(status);
    },
  );

  const newSession = async (onlyIfEmpty = false) => {
    if (changing) return;
    changing = true;
    setChangingSession(true);
    try {
      const id = await client().aiSessionCreate(onlyIfEmpty);
      if (disposed) return;
      setSessionId(id);
      await refreshSessions();
    } catch (error) {
      failed(error);
    } finally {
      changing = false;
      if (!disposed) setChangingSession(false);
    }
  };

  const deleteSession = async (id: string) => {
    if (changing || pendingSessions().has(id)) return;
    changing = true;
    setChangingSession(true);
    try {
      await client().aiSessionDeleteConversation(id);
      const result = await refreshSessions();
      if (disposed) return;
      if (id === sessionId()) {
        const load = listLoad;
        const latest = result ?? (await client().aiSessionList());
        if (disposed) return;
        if (!result && load === listLoad) setSessions(latest);
        const next = latest.activeId ?? latest.sessions[0]?.id;
        if (next) setSessionId(next);
        else {
          const created = await client().aiSessionCreate(true);
          if (disposed) return;
          setSessionId(created);
          await refreshSessions();
        }
      }
    } catch (error) {
      failed(error);
    } finally {
      changing = false;
      if (!disposed) setChangingSession(false);
    }
  };

  const startTurn = async (request: StartTurn_Deserialize) => {
    const id = request.sessionId;
    setPendingSessions((sessions) => new Set(sessions).add(id));
    try {
      return await client().aiStartTurn(request);
    } finally {
      if (!disposed) {
        setPendingSessions((sessions) => {
          const next = new Set(sessions);
          next.delete(id);
          return next;
        });
        setLastSettled({ sessionId: id });
        void refreshSessions().catch(failed);
      }
    }
  };

  const profile = async (id: string) => {
    if (savingProfile) return;
    savingProfile = true;
    setProfilePending(true);
    try {
      await client().aiProfilesSave(null, id);
      await refreshProfiles();
    } catch (error) {
      failed(error);
    } finally {
      savingProfile = false;
      if (!disposed) setProfilePending(false);
    }
  };

  return (
    <section
      aria-label="Terax assistant"
      class="relative flex h-full min-h-0 min-w-0 flex-col overflow-hidden bg-card text-foreground"
    >
      <div
        data-drag-chat=""
        class="flex h-11 shrink-0 cursor-grab touch-none items-center justify-between gap-2 border-b border-border/60 px-3"
      >
        <Show
          when={!props.connect}
          fallback={<span class="px-1 text-xs font-medium">Ask Terax</span>}
        >
          <div class="flex min-w-0 items-center gap-1.5">
            <DropdownMenu
              label="Assistant profile"
              class="[--menu-content-min-width:15rem]"
              trigger={({ id, triggerId, open, toggle, onKeyDown }) => (
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  aria-label="Assistant profile"
                  aria-haspopup="menu"
                  aria-controls={id}
                  aria-expanded={open() ? "true" : "false"}
                  disabled={profilePending()}
                  id={triggerId}
                  onKeyDown={onKeyDown}
                  onClick={toggle}
                >
                  <Icon
                    icon={profileIcons[activeProfile()?.icon ?? "spark"]}
                    size={11}
                  />
                  <span class="max-w-28 truncate">
                    {activeProfile()?.name ?? "Terax"}
                  </span>
                  <Icon icon={ArrowDown01Icon} size={10} />
                </Button>
              )}
            >
              {() => (
                <>
                  <For each={managedGroups}>
                    {(builtIn) => {
                      const options = () =>
                        profiles().filter((item) => item.builtIn === builtIn);
                      return (
                        <Show when={options().length}>
                          <Show when={!builtIn}>
                            <MenuSeparator />
                          </Show>
                          <MenuLabel class="px-2 py-1 text-[10px] font-medium uppercase tracking-wide text-muted-foreground">
                            {builtIn ? "Built-in" : "Custom"}
                          </MenuLabel>
                          <For each={options()} keyed={(item) => item.id}>
                            {(item) => (
                              <MenuItem
                                class={cn(
                                  "items-start gap-2 text-xs",
                                  item().id === profileId() && "bg-accent/40",
                                )}
                                onSelect={() => void profile(item().id)}
                              >
                                <Icon
                                  icon={profileIcons[item().icon]}
                                  size={13}
                                  class="mt-0.5 shrink-0 text-muted-foreground"
                                />
                                <span class="flex min-w-0 flex-1 flex-col">
                                  <span class="truncate">{item().name}</span>
                                  <span class="truncate text-[10.5px] text-muted-foreground">
                                    {item().description}
                                  </span>
                                </span>
                                <Show when={item().id === profileId()}>
                                  <Icon icon={Tick02Icon} size={12} />
                                </Show>
                              </MenuItem>
                            )}
                          </For>
                        </Show>
                      );
                    }}
                  </For>
                  <MenuSeparator />
                  <MenuItem
                    class="gap-2 text-xs text-muted-foreground"
                    onSelect={() => props.onOpenSettings("assistant")}
                  >
                    <Icon icon={Settings01Icon} size={12} />
                    Manage personas
                  </MenuItem>
                </>
              )}
            </DropdownMenu>
            {contextHost}
          </div>
        </Show>
        <div class="flex min-w-0 items-center gap-1">
          <Show when={!props.connect}>
            <SessionPicker
              sessions={sessions()?.sessions ?? []}
              activeId={sessionId()}
              disabled={changingSession()}
              onSelect={(id) => void switchSession(id)}
              onNew={() => void newSession()}
              onRemove={(id) => void deleteSession(id)}
              onRename={(id, title) => {
                void client()
                  .aiSessionRename(id, title)
                  .then(refreshSessions)
                  .catch(failed);
              }}
            />
          </Show>
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label="Close chat"
            title="Close"
            onClick={props.onClose}
          >
            <Icon icon={Cancel01Icon} size={12} strokeWidth={1.75} />
          </Button>
        </div>
      </div>
      <Show when={error()}>
        <div
          role="alert"
          class="mx-3 mt-2 flex items-start justify-between gap-1 rounded-md border border-destructive/40 bg-destructive/10 p-2 text-xs text-destructive"
        >
          <span class="wrap-anywhere">{error()}</span>
          <button
            type="button"
            class="underline"
            onClick={() => setError(undefined)}
          >
            Dismiss
          </button>
        </div>
      </Show>
      <For each={backgroundSessions()}>
        {(id) => {
          const topic = createMemo(() => client().useTurn(id));
          createEffect(
            () => string(record(record(topic().value)?.pendingApproval)?.id),
            (approval) => {
              if (approval) watchApproval(id, approval);
            },
          );
          return null;
        }}
      </For>
      <Show
        when={!props.connect && sessionId()}
        keyed
        fallback={
          props.connect ? (
            <Connect onConnect={() => props.onOpenSettings("models")} />
          ) : (
            <p class="flex flex-1 items-center justify-center text-[11px] text-muted-foreground">
              <Show when={error()} fallback="Loading sessions…">
                <Button
                  type="button"
                  size="xs"
                  onClick={() => {
                    setError(undefined);
                    void refreshSessions().catch(failed);
                  }}
                >
                  Retry loading sessions
                </Button>
              </Show>
            </p>
          )
        }
      >
        {(id) => (
          <ChatSession
            sessionId={id}
            draft={draft()}
            planMode={planMode()}
            onDraft={setDraft}
            onPlanMode={setPlanMode}
            contextHost={contextHost}
            onRunInTerminal={props.onRunInTerminal}
            providerAvailable={props.providerAvailable}
            onAgentStatus={setViewStatus}
            onApproval={
              props.onApprovalPending
                ? (approval) => watchApproval(id, approval)
                : undefined
            }
            client={client()}
            visible={props.visible}
            settings={props.settings}
            cwd={props.cwd}
            workspaceRoot={props.workspaceRoot}
            workspace={props.workspace}
            activeFile={props.activeFile}
            terminalPrivate={props.terminalPrivate}
            attachmentPath={props.attachmentPath}
            onAttachmentConsumed={props.onAttachmentConsumed}
            selection={props.selection}
            onSelectionConsumed={props.onSelectionConsumed}
            pending={pendingSessions().has(id)}
            profilePending={profilePending()}
            settlement={
              lastSettled()?.sessionId === id ? lastSettled() : undefined
            }
            onStartTurn={startTurn}
            onOpenSettings={props.onOpenSettings}
            onReviewEdit={props.onReviewEdit}
          />
        )}
      </Show>
    </section>
  );
}

function Connect(props: { onConnect: () => void }) {
  return (
    <div class="flex flex-1 flex-col items-center justify-center gap-4 px-10 text-center">
      <img src="/logo.png" alt="" class="size-14 opacity-90" />
      <div class="space-y-1.5">
        <p class="text-[14px] font-semibold tracking-tight">
          Ask Terax anything
        </p>
        <p class="max-w-72 text-xs leading-relaxed text-muted-foreground">
          Use your own API key or a model that runs on this computer.
        </p>
      </div>
      <Button type="button" size="sm" onClick={() => props.onConnect()}>
        Choose a model
      </Button>
    </div>
  );
}

function ChatSession(
  props: Omit<ChatPaneProps, "onClose" | "client" | "onApprovalPending"> & {
    onApproval?: (id: string) => void;
    sessionId: string;
    client: ChatClient;
    pending: boolean;
    contextHost: HTMLElement;
    profilePending: boolean;
    settlement?: { sessionId: string };
    onStartTurn: (
      request: StartTurn_Deserialize,
    ) => ReturnType<ChatClient["aiStartTurn"]>;
    draft: Draft;
    planMode: boolean;
    onDraft: (draft: Draft) => void;
    onPlanMode: (enable: boolean) => void;
  },
) {
  const [history, setHistory] = createSignal<ChatMessage[]>([]);
  const [loading, setLoading] = createSignal(true);
  const [historyError, setHistoryError] = createSignal<string>();
  const [view, setView] = createSignal<TurnView>();
  const [submitting, setSubmitting] = createSignal(false);
  const [cancelling, setCancelling] = createSignal(false);
  const [approvalDecision, setApprovalDecision] = createSignal<{
    id: string;
    error?: string;
  }>();
  const answeredId = () =>
    approvalDecision()?.error === undefined
      ? approvalDecision()?.id
      : undefined;
  const [failure, setFailure] = createSignal<string>();
  const [dismissed, setDismissed] = createSignal<string>();
  const [compactDismissed, setCompactDismissed] = createSignal<string>();
  const [settledAttempt, setSettledAttempt] = createSignal<string>();
  const [review, setReview] = createSignal(false);
  const [todos, setTodos] = createSignal<Value[]>([]);
  const [plan, setPlan] = createSignal<QueuedEdit_Serialize[]>([]);
  const [decisionBusy, setDecisionBusy] = createSignal(false);
  const [planError, setPlanError] = createSignal<string>();
  const [modelOverride, setModelOverride] = createSignal<string>();
  const [favoritesOverride, setFavoritesOverride] = createSignal<string[]>();
  const [recentsOverride, setRecentsOverride] = createSignal<string[]>();
  let modelWrite: Promise<unknown> | undefined;
  let favoriteWrite: Promise<unknown> | undefined;
  const models = createMemo(() => props.client.models(props.settings));
  const [retryDraft, setRetryDraft] = createSignal<Draft>();
  let launch: { initialAttempt?: string } | undefined;
  let cancellingTurn = false;
  let disposed = false;
  let historyLoad = 0;
  let planLoad = 0;
  let todoLoad = 0;
  let projected: TurnView | undefined;
  onCleanup(() => {
    disposed = true;
    props.onAgentStatus?.(undefined);
  });

  const setError = (error: unknown) => {
    if (!disposed) setFailure(message(error));
  };

  const loadHistory = async () => {
    const load = ++historyLoad;
    try {
      const conversation = await props.client.aiSessionLoadConversation(
        props.sessionId,
      );
      const messages = messagesFromHistory(conversation?.messages ?? []);
      if (!disposed && load === historyLoad) {
        setHistory(messages);
        setHistoryError(undefined);
        setLoading(false);
      }
      return messages;
    } catch (error) {
      if (load === historyLoad && !disposed) {
        setLoading(false);
        setHistoryError(message(error));
      }
      return undefined;
    }
  };

  const loadPlan = async () => {
    const load = ++planLoad;
    try {
      const edits = await props.client.aiPendingPlan(props.sessionId);
      if (!disposed && load === planLoad) setPlan(edits);
    } catch (error) {
      if (load === planLoad) setError(error);
    }
  };

  const loadTodos = async () => {
    if (!props.client.aiTodosLoad) return;
    const load = ++todoLoad;
    try {
      const items = await props.client.aiTodosLoad(props.sessionId);
      if (!disposed && load === todoLoad) setTodos(items);
    } catch (error) {
      if (load === todoLoad) setError(error);
    }
  };

  const observeTurn = createMemo(
    () => props.visible !== false || props.pending || submitting(),
  );
  const topic = createMemo(() =>
    observeTurn() ? props.client.useTurn(props.sessionId) : undefined,
  );
  createEffect(
    () => readTurn(topic()?.value, projected),
    (next) => {
      if (!next) return;
      projected = next;
      setView(next);
    },
  );
  createEffect(
    () => {
      if (props.visible === false) return;
      const value = view();
      return {
        attempt: value?.attempt,
        status: value?.status,
        approval: value?.pendingApproval?.id,
        gap: value?.gap,
        checkpoint: value?.checkpoint,
        todoCall: value?.todoCall,
        settlement: props.settlement,
      };
    },
    (current, previous) => {
      if (!current) return;
      if (
        !previous ||
        current.todoCall !== previous.todoCall ||
        (current.gap &&
          current.status !== "running" &&
          current.status !== previous.status)
      ) {
        void loadTodos();
      }
      if (
        !previous ||
        current.attempt !== previous.attempt ||
        current.status !== previous.status ||
        current.settlement !== previous.settlement ||
        current.gap !== previous.gap ||
        (current.gap && current.checkpoint !== previous.checkpoint) ||
        current.approval !== previous.approval
      )
        void loadHistory();
      if (
        !previous ||
        current.settlement !== previous.settlement ||
        (current.status !== "running" && current.status !== previous.status)
      ) {
        void loadPlan();
      }
    },
  );
  createEffect(
    () => (props.visible !== false ? props.selection : undefined),
    (selection) => {
      if (!selection) return;
      untrack(() => {
        props.onDraft({
          ...props.draft,
          attachments: [...props.draft.attachments, selection],
        });
        props.onSelectionConsumed?.();
      });
    },
  );
  createEffect(
    () => (props.visible !== false ? props.attachmentPath : undefined),
    (path) => {
      if (!path) return;
      untrack(() => {
        if (!props.draft.paths.includes(path)) {
          props.onDraft({
            ...props.draft,
            paths: [...props.draft.paths, path],
          });
        }
        props.onAttachmentConsumed?.();
      });
    },
  );
  createEffect(
    () => props.settings?.defaultModelId,
    (modelId) => {
      setModelOverride((current) =>
        modelId === current ? undefined : current,
      );
    },
  );

  createEffect(
    () =>
      [
        props.settings?.favoriteModelIds,
        props.settings?.recentModelIds,
      ] as const,
    ([favorites, recents]) => {
      setFavoritesOverride((current) =>
        sameIds(current, favorites) ? undefined : current,
      );
      setRecentsOverride((current) =>
        sameIds(current, recents) ? undefined : current,
      );
    },
  );
  const modelId = () => modelOverride() ?? props.settings?.defaultModelId ?? "";
  const favorites = () =>
    favoritesOverride() ?? props.settings?.favoriteModelIds ?? [];
  const recents = () =>
    recentsOverride() ?? props.settings?.recentModelIds ?? [];
  const chooseModel = async (id: string) => {
    const next = [id, ...recents().filter((item) => item !== id)].slice(0, 5);
    setModelOverride(id);
    setRecentsOverride(next);
    const save = () =>
      props.client.settingsUpdate(
        { defaultModelId: id, recentModelIds: next },
        true,
      );
    const write = modelWrite ? modelWrite.catch(() => {}).then(save) : save();
    modelWrite = write;
    try {
      await write;
    } catch (error) {
      if (disposed || modelWrite !== write) return;
      setModelOverride(undefined);
      setRecentsOverride(undefined);
      setError(error);
    } finally {
      if (modelWrite === write) modelWrite = undefined;
    }
  };
  const toggleFavoriteModel = async (id: string) => {
    const previous = favorites();
    const next = previous.includes(id)
      ? previous.filter((item) => item !== id)
      : [...previous, id];
    setFavoritesOverride(next);
    const save = () =>
      props.client.settingsUpdate({ favoriteModelIds: next }, true);
    const write = favoriteWrite
      ? favoriteWrite.catch(() => {}).then(save)
      : save();
    favoriteWrite = write;
    try {
      await write;
    } catch (error) {
      if (disposed || favoriteWrite !== write) return;
      setFavoritesOverride(undefined);
      setError(error);
    } finally {
      if (favoriteWrite === write) favoriteWrite = undefined;
    }
  };

  const busy = () =>
    submitting() ||
    props.pending ||
    (view()?.status === "running" && view()?.attempt !== settledAttempt());

  createEffect(busy, (active) => {
    if (!active) setCancelling(false);
  });

  const currentApproval = createMemo(() => {
    if (!busy()) return undefined;
    const turn = view();
    if (turn?.approval) return turn.approval;
    const pending = turn?.pendingApproval;
    if (!pending) return undefined;
    for (let index = history().length - 1; index >= 0; index--) {
      const part = history()[index].parts.find(
        (part) =>
          part.toolCallId === pending.toolCallId &&
          part.state === "approval-requested" &&
          record(part.approval)?.id === pending.id,
      );
      if (part) return part;
    }
  });

  createEffect(
    () => {
      const turn = view();
      const approval =
        turn?.pendingApproval?.id ??
        string(record(turn?.approval?.approval)?.id);
      return busy() && approval !== answeredId() ? approval : undefined;
    },
    (approval) => {
      if (approval) props.onApproval?.(approval);
    },
  );
  const liveMessages = createMemo(() => {
    const turn = view();
    return busy() &&
      turn?.status === "running" &&
      !turn.gap &&
      turn.attempt !== settledAttempt()
      ? turn.messages.filter((item) => item.parts.length > 0)
      : [];
  });
  const liveTurnId = createMemo(() => {
    const current = view();
    if (current?.status === "running" && !current.gap) return current.id;
  });
  const durableMessages = createMemo(() => {
    const contents = history();
    const id = liveTurnId();
    if (!id) return contents;
    const index = lastIndex(
      contents,
      (item) => item.role === "user" && item.id === id,
    );
    return index >= 0 ? contents.slice(0, index + 1) : contents;
  });
  const visibleMessages = createMemo(() => {
    const streaming = liveMessages();
    return streaming.length ? [...durableMessages(), ...streaming] : history();
  });

  const lastUser = () => getLastUser(history());
  const lastFailedUser = () => {
    const user = lastUser();
    return user?.turnError && user.turnError !== "turn cancelled"
      ? user
      : undefined;
  };
  const approvalId = () => string(record(currentApproval()?.approval)?.id);
  const approvalError = () => {
    const decision = approvalDecision();
    return decision?.error && decision.id === approvalId()
      ? decision.error
      : undefined;
  };
  const visibleError = () => {
    if (historyError()) return historyError();
    if (approvalError()) return approvalError();
    if (failure()) return failure();
    if (!busy() && lastFailedUser()?.id !== dismissed())
      return lastFailedUser()?.turnError;
  };

  const statusLabel = createMemo(() => {
    if (!busy()) return undefined;
    if (view()?.pendingApproval || view()?.approval) return "Awaiting approval";
    return view()?.step ?? "Working…";
  });
  const statusError = createMemo(() => !busy() && Boolean(visibleError()));
  createEffect(
    () => [statusLabel(), statusError()] as const,
    ([label, error]) => {
      props.onAgentStatus?.(
        label
          ? { label }
          : error
            ? { label: "Assistant error", error }
            : undefined,
      );
    },
  );

  const run = async (input: Draft, retryUserId?: string) => {
    if (
      launch ||
      busy() ||
      loading() ||
      historyError() ||
      decisionBusy() ||
      props.profilePending
    )
      return;
    const text = input.text.trim();
    if (
      !retryUserId &&
      !text &&
      !input.attachments.length &&
      !input.paths.length
    )
      return;
    const previousUser = lastUser()?.id;
    const launchState = { initialAttempt: view()?.attempt };
    launch = launchState;
    setSubmitting(true);
    const selectedModel = modelId();
    setFailure(undefined);
    setRetryDraft(undefined);
    setDismissed(undefined);
    setApprovalDecision(undefined);
    if (!retryUserId) props.onDraft(emptyDraft());
    let failed = false;
    try {
      // Pass paths to Rust. The authorized filesystem bridge resolves and reads
      // workspace paths and applies the same attachment policy as the runtime.
      const workspaceRoot = props.workspaceRoot;
      const request = {
        sessionId: props.sessionId,
        modelId: selectedModel || null,
        text,
        attachments: input.attachments,
        attachmentPaths: input.paths.map((path) =>
          /^(?:[/\\]|[a-zA-Z]:)/.test(path) || !workspaceRoot
            ? path
            : `${workspaceRoot.replace(/[/\\]$/, "")}/${path}`,
        ),
        environment: {
          workspaceRoot: workspaceRoot ?? null,
          cwd: props.terminalPrivate ? null : (props.cwd ?? null),
          activeFile: props.activeFile ?? null,
          terminalPrivate: props.terminalPrivate ?? false,
        },
        workspace: props.workspace ?? null,
        planMode: props.planMode,
        retryUserId,
      };
      await props.onStartTurn(request);
    } catch (error) {
      failed = message(error) !== "turn cancelled";
      if (failed) setError(error);
    } finally {
      if (!disposed && view()?.attempt !== launchState.initialAttempt) {
        setSettledAttempt(view()?.attempt);
      }
      if (!disposed) {
        const latest = await loadHistory();
        if (!disposed) {
          const user = latest && getLastUser(latest);
          const persisted =
            !!user && (user.id !== previousUser || user.id === retryUserId);
          if (!persisted && latest && !retryUserId) {
            if (failed) setRetryDraft(input);
            const current = props.draft;
            if (
              !current.text &&
              !current.attachments.length &&
              !current.paths.length
            ) {
              props.onDraft(input);
            }
          }
          launch = undefined;
          setSubmitting(false);
          setCancelling(false);
          void loadPlan();
        }
      }
    }
  };

  const cancel = async () => {
    if (cancellingTurn || !busy()) return;
    cancellingTurn = true;
    setCancelling(true);
    try {
      await props.client.aiCancelTurn(props.sessionId);
    } catch (error) {
      setError(error);
      if (!disposed) setCancelling(false);
    } finally {
      cancellingTurn = false;
    }
  };

  const approve = async (id: string, approved: boolean) => {
    if (answeredId() === id || approvalId() !== id) return;
    const request = { id };
    setApprovalDecision(request);
    try {
      await props.client.aiApprovalDecision(props.sessionId, id, approved);
    } catch (error) {
      if (!disposed && approvalDecision() === request)
        setApprovalDecision({ id, error: message(error) });
    }
  };

  const reviewEdits = async (
    edits: QueuedEdit_Serialize[],
    accept: boolean,
  ) => {
    if (busy() || decisionBusy()) return;
    setDecisionBusy(true);
    setPlanError(undefined);
    try {
      for (const edit of edits) {
        await props.client.aiPlanDecision(
          props.sessionId,
          edit.id,
          accept,
          props.workspace ?? null,
        );
      }
    } catch (error) {
      if (!disposed) setPlanError(message(error));
    } finally {
      if (!disposed) {
        await loadPlan();
        if (!disposed) setDecisionBusy(false);
      }
    }
  };

  let composer!: HTMLDivElement;
  onSettled(() => {
    // The first conversation can arrive after the window took the keyboard.
    const active = document.activeElement;
    if (active?.matches("[data-ask-terax]") && active.contains(composer))
      composer.querySelector("textarea")?.focus({ preventScroll: true });
  });
  const Composer = () => (
    <ChatComposer
      workspace={props.workspace}
      workspaceRoot={props.workspaceRoot}
      sessionId={props.visible === false ? null : props.sessionId}
      draft={props.draft}
      busy={busy()}
      cancelPending={cancelling()}
      enabled={
        !loading() &&
        !historyError() &&
        !decisionBusy() &&
        !props.profilePending
      }
      models={models()}
      modelId={modelId()}
      favoriteModelIds={favorites()}
      recentModelIds={recents()}
      providerAvailable={props.providerAvailable}
      planMode={props.planMode}
      pendingEdits={plan().length}
      onDraft={props.onDraft}
      onModel={(id) => void chooseModel(id)}
      onFavoriteModel={(id) => void toggleFavoriteModel(id)}
      onPlanMode={props.onPlanMode}
      onReview={() => {
        setReview(true);
        void loadPlan();
      }}
      onSettings={() => props.onOpenSettings("models")}
      onSubmit={() => void run(props.draft)}
      onCancel={() => void cancel()}
      onError={setError}
    />
  );

  return (
    <>
      <Portal mount={props.contextHost}>
        <ChatContext
          history={durableMessages()}
          projected={liveMessages()}
          modelId={modelId()}
          modelName={
            models().find((model) => model.id === modelId())?.name ?? modelId()
          }
          limit={getModelContextLimit(
            modelId(),
            endpointContextLimit(modelId(), props.settings?.customEndpoints) ??
              props.settings?.openaiCompatibleContextLimit ??
              undefined,
          )}
        />
      </Portal>
      <ChatMessages
        messages={visibleMessages()}
        onRunInTerminal={props.onRunInTerminal}
        onSuggest={(text) => {
          props.onDraft({ ...props.draft, text });
          composer.querySelector("textarea")?.focus();
        }}
        busy={busy()}
        streamingId={liveMessages().at(-1)?.id}
        step={view()?.step}
        approval={currentApproval()}
        approvalBusy={
          answeredId() !== undefined && answeredId() === approvalId()
        }
        compacted={
          view()?.attempt === compactDismissed() ? undefined : view()?.compacted
        }
        hitStepCap={view()?.hitStepCap}
        error={visibleError()}
        loading={loading()}
        onContinue={() =>
          void run({
            ...emptyDraft(),
            text: "Continue from where you stopped. Don't recap — just keep going.",
          })
        }
        onApprove={(id, approved) => void approve(id, approved)}
        onDismissCompaction={() => setCompactDismissed(view()?.attempt)}
        onDismissError={() => {
          if (approvalError()) {
            setApprovalDecision(undefined);
            return;
          }
          setFailure(undefined);
          setDismissed(lastFailedUser()?.id);
        }}
        onRetry={
          historyError()
            ? () => {
                void loadHistory();
              }
            : lastFailedUser() || retryDraft()
              ? () => {
                  const failed = lastFailedUser();
                  const input = retryDraft() ?? emptyDraft();
                  void run(input, retryDraft() ? undefined : failed?.id);
                }
              : undefined
        }
        onError={setError}
      />
      <TodoStrip items={todos()} />
      <div ref={composer}>
        <Composer />
      </div>
      <Show when={review()}>
        <ReviewPlan
          edits={plan()}
          error={planError()}
          busy={busy() || decisionBusy()}
          onDismiss={() => setReview(false)}
          onDecision={(edits, accept) => void reviewEdits(edits, accept)}
          onOpen={
            props.onReviewEdit
              ? (edit) => {
                  void props
                    .onReviewEdit?.(props.sessionId, edit)
                    .then(() => {
                      setReview(false);
                      return loadPlan();
                    })
                    .catch((error: unknown) => setPlanError(message(error)));
                }
              : undefined
          }
        />
      </Show>
    </>
  );
}

const sessionRow =
  "flex h-8 w-full min-w-0 shrink-0 items-center gap-2 rounded-lg px-2 text-left text-xs font-medium outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50 disabled:opacity-50";

function SessionPicker(props: {
  sessions: SessionList_Serialize["sessions"];
  activeId?: string;
  disabled: boolean;
  onSelect: (id: string) => void;
  onNew: () => void;
  onRemove: (id: string) => void;
  onRename: (id: string, title: string) => void;
}) {
  const [renaming, setRenaming] = createSignal<string>();
  const sessions = createMemo(() =>
    [...props.sessions].sort((a, b) => b.updatedAt - a.updatedAt),
  );
  return (
    <Popover
      label="Chat sessions"
      align="end"
      class="w-64 gap-0.5 rounded-2xl p-1.5"
      onOpen={() => setRenaming(undefined)}
      trigger={({ id, open, toggle }) => (
        <button
          type="button"
          title="Switch session"
          aria-label="Switch session"
          aria-expanded={open() ? "true" : "false"}
          aria-haspopup="dialog"
          aria-controls={id}
          onClick={toggle}
          class="flex min-w-0 max-w-40 items-center gap-1 rounded-md px-1.5 py-1 text-[11px] text-muted-foreground hover:bg-accent hover:text-foreground"
        >
          <span class="truncate">
            {props.sessions.find((session) => session.id === props.activeId)
              ?.title || "New chat"}
          </span>
          <Icon
            icon={ArrowDown01Icon}
            size={11}
            strokeWidth={2}
            class="shrink-0"
          />
        </button>
      )}
    >
      {(close) => (
        <>
          <button
            type="button"
            class={sessionRow}
            disabled={props.disabled}
            onClick={() => {
              props.onNew();
              close();
            }}
          >
            <Icon icon={Add01Icon} size={14} strokeWidth={1.75} />
            New chat
          </button>
          <Show when={sessions().length}>
            <hr class="-mx-1.5 my-1 border-border/70" />
          </Show>
          <div class="flex max-h-80 min-h-0 flex-col gap-0.5 overflow-y-auto">
            <For each={sessions()} keyed={(item) => item.id}>
              {(item) => {
                const title = () => item().title || "New chat";
                return (
                  <Show
                    when={renaming() === item().id}
                    fallback={
                      <div
                        class={[
                          "group/session relative flex shrink-0 items-center rounded-lg hover:bg-accent",
                          item().id === props.activeId && "bg-accent/60",
                        ]}
                      >
                        <button
                          type="button"
                          class={[
                            sessionRow,
                            "group-focus-within/session:pr-15 group-hover/session:pr-15 hover:bg-transparent",
                          ]}
                          aria-current={
                            item().id === props.activeId ? "true" : undefined
                          }
                          disabled={props.disabled}
                          onClick={() => {
                            props.onSelect(item().id);
                            close();
                          }}
                        >
                          <span class="truncate">{title()}</span>
                        </button>
                        <span class="absolute right-1 flex opacity-0 group-focus-within/session:opacity-100 group-hover/session:opacity-100">
                          <Button
                            type="button"
                            size="icon-xs"
                            variant="ghost"
                            class="rounded-md text-muted-foreground"
                            aria-label={`Rename ${title()}`}
                            title="Rename"
                            disabled={props.disabled}
                            onClick={() => setRenaming(item().id)}
                          >
                            <Icon
                              icon={Edit02Icon}
                              size={13}
                              strokeWidth={1.75}
                            />
                          </Button>
                          <Button
                            type="button"
                            size="icon-xs"
                            variant="ghost"
                            class="rounded-md text-muted-foreground"
                            aria-label={`Delete ${title()}`}
                            title="Delete"
                            disabled={props.disabled}
                            onClick={() => props.onRemove(item().id)}
                          >
                            <Icon
                              icon={Delete02Icon}
                              size={13}
                              strokeWidth={1.75}
                            />
                          </Button>
                        </span>
                      </div>
                    }
                  >
                    <form
                      class="flex shrink-0"
                      onSubmit={(event) => {
                        event.preventDefault();
                        const field =
                          event.currentTarget.elements.namedItem("title");
                        if (
                          field instanceof HTMLInputElement &&
                          field.value.trim()
                        ) {
                          props.onRename(item().id, field.value.trim());
                        }
                        setRenaming(undefined);
                      }}
                    >
                      <input
                        ref={(field) =>
                          queueMicrotask(() => {
                            field.focus();
                            field.select();
                          })
                        }
                        name="title"
                        aria-label="Session title"
                        value={item().title}
                        class="h-8 min-w-0 flex-1 rounded-lg border border-border bg-background px-2 text-xs outline-none focus-visible:border-ring"
                        onKeyDown={(event) => {
                          if (event.key !== "Escape" || event.isComposing)
                            return;
                          event.stopPropagation();
                          setRenaming(undefined);
                        }}
                      />
                    </form>
                  </Show>
                );
              }}
            </For>
          </div>
        </>
      )}
    </Popover>
  );
}
