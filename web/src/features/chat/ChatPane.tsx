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
import { getModelContextLimit, type ProviderId } from "@/features/chat/config";
import { Button } from "@/ui/button";
import { Popover } from "@/ui/Popover";
import {
  Dropdown,
  DropdownGroup,
  DropdownGroupLabel,
  DropdownItem,
  DropdownSeparator,
} from "@/ui/Dropdown";
import { Icon } from "@/ui/Icon";
import { menuRow, menuSeparator } from "@/ui/menuStyles";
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
  composerHost?: HTMLElement;
  controlsHost?: HTMLElement;
  providerAvailable?: (provider: ProviderId) => boolean;
  onAgentStatus?: (
    state: { label: string; error?: boolean } | undefined,
  ) => void;
  onApprovalPending?: () => void;
  onOpenConversation?: () => void;
  onExpand?: () => void;
  onClose: () => void;
  onOpenSettings: (section?: "models" | "agents") => void;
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
    if (changing || id === sessionId()) return;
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
      active: sessionId(),
      busy: changingSession(),
    }),
    ({ id, active, busy }) => {
      if (!id || busy) return;
      setApprovalSession(undefined);
      if (id !== active) void switchSession(id);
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
      if (result && id === sessionId()) {
        const next = result.activeId ?? result.sessions[0]?.id;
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
        class={cn(
          "flex h-11 shrink-0 items-center justify-between gap-2 border-b border-border/60 px-3",
          props.onExpand && "cursor-grab touch-none",
        )}
      >
        <div class="flex min-w-0 items-center gap-1.5">
          <Dropdown
            label="Assistant profile"
            class="min-w-60"
            trigger={(Trigger) => (
              <Trigger
                as={Button}
                type="button"
                size="xs"
                variant="ghost"
                aria-label="Assistant profile"
                disabled={profilePending()}
              >
                <Icon
                  icon={profileIcons[activeProfile()?.icon ?? "spark"]}
                  size={11}
                />
                <span class="max-w-28 truncate">
                  {activeProfile()?.name ?? "Terax"}
                </span>
                <Icon icon={ArrowDown01Icon} size={10} />
              </Trigger>
            )}
          >
            {(close) => (
              <>
                <For each={managedGroups}>
                  {(builtIn) => {
                    const options = () =>
                      profiles().filter((item) => item.builtIn === builtIn);
                    return (
                      <Show when={options().length}>
                        <Show
                          when={
                            !builtIn && profiles().some((item) => item.builtIn)
                          }
                        >
                          <DropdownSeparator class={menuSeparator} />
                        </Show>
                        <DropdownGroup>
                          <DropdownGroupLabel
                            class={cn(
                              "px-2 pb-1 text-[10px] font-medium tracking-wide text-muted-foreground uppercase",
                              builtIn ? "pt-1.5" : "pt-1",
                            )}
                          >
                            {builtIn ? "Built-in" : "Custom"}
                          </DropdownGroupLabel>
                          <For each={options()} keyed={(item) => item.id}>
                            {(item) => (
                              <DropdownItem
                                as="button"
                                type="button"
                                class={cn(
                                  menuRow,
                                  "items-start gap-2 text-[12px]",
                                  builtIn && "pr-2",
                                  item().id === profileId() && "bg-accent/40",
                                )}
                                onSelect={() => {
                                  close();
                                  void profile(item().id);
                                }}
                              >
                                <Icon
                                  icon={profileIcons[item().icon]}
                                  size={13}
                                  strokeWidth={1.75}
                                  class={cn(
                                    "mt-0.5",
                                    builtIn && item().id === profileId()
                                      ? "text-foreground"
                                      : "text-muted-foreground",
                                  )}
                                />
                                <span class="flex min-w-0 flex-1 flex-col">
                                  <span class="truncate">{item().name}</span>
                                  <span class="truncate text-[10.5px] text-muted-foreground">
                                    {item().description}
                                  </span>
                                </span>
                                <Show when={item().id === profileId()}>
                                  <Icon
                                    icon={Tick02Icon}
                                    size={12}
                                    strokeWidth={2}
                                    class="mt-0.5 text-foreground"
                                  />
                                </Show>
                              </DropdownItem>
                            )}
                          </For>
                        </DropdownGroup>
                      </Show>
                    );
                  }}
                </For>
                <Show when={profiles().length}>
                  <DropdownSeparator class={menuSeparator} />
                </Show>
                <DropdownItem
                  as="button"
                  type="button"
                  class={cn(menuRow, "gap-2 text-[12px] text-muted-foreground")}
                  onSelect={() => {
                    close();
                    props.onOpenSettings("agents");
                  }}
                >
                  <Icon icon={Settings01Icon} size={12} />
                  Manage agents…
                </DropdownItem>
              </>
            )}
          </Dropdown>
          {contextHost}
        </div>
        <div class="flex min-w-0 items-center gap-1">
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
          <Show when={props.onExpand}>
            <Button
              type="button"
              variant="ghost"
              size="xs"
              onClick={() => props.onExpand?.()}
            >
              Expand
            </Button>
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
        when={sessionId()}
        keyed
        fallback={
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
        }
      >
        {(id) => (
          <ChatSession
            sessionId={id}
            draft={draft()}
            planMode={planMode()}
            onDraft={setDraft}
            onPlanMode={setPlanMode}
            onExpand={props.onExpand}
            contextHost={contextHost}
            onRunInTerminal={props.onRunInTerminal}
            providerAvailable={props.providerAvailable}
            controlsHost={props.controlsHost}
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
            composerHost={props.composerHost}
            onOpenConversation={props.onOpenConversation}
            onReviewEdit={props.onReviewEdit}
          />
        )}
      </Show>
    </section>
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
  const [answered, setAnswered] = createSignal<string>();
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
      return busy() && approval !== answered() ? approval : undefined;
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
  const visibleError = () => {
    if (historyError()) return historyError();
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
    props.onOpenConversation?.();
    setFailure(undefined);
    setRetryDraft(undefined);
    setDismissed(undefined);
    setAnswered(undefined);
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
    if (answered() === id || record(currentApproval()?.approval)?.id !== id)
      return;
    setAnswered(id);
    try {
      await props.client.aiApprovalDecision(props.sessionId, id, approved);
    } catch (error) {
      if (!disposed) setAnswered(undefined);
      setError(error);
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
      controlsHost={props.controlsHost}
      providerAvailable={props.providerAvailable}
      planMode={props.planMode}
      pendingEdits={plan().length}
      onDraft={props.onDraft}
      onModel={(id) => void chooseModel(id)}
      onFavoriteModel={(id) => void toggleFavoriteModel(id)}
      onPlanMode={props.onPlanMode}
      onReview={() => {
        props.onOpenConversation?.();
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
            props.settings?.openaiCompatibleContextLimit ?? undefined,
          )}
        />
      </Portal>
      <ChatMessages
        messages={visibleMessages()}
        onRunInTerminal={props.onRunInTerminal}
        onSuggest={
          props.onExpand
            ? (text) => {
                props.onDraft({ ...props.draft, text });
                props.composerHost?.querySelector("textarea")?.focus();
              }
            : undefined
        }
        busy={busy()}
        streamingId={liveMessages().at(-1)?.id}
        step={view()?.step}
        approval={currentApproval()}
        approvalBusy={
          answered() === record(currentApproval()?.approval)?.id &&
          answered() !== undefined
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
      <Show when={props.composerHost} fallback={<Composer />}>
        {(host) => (
          <Portal mount={host()}>
            <Composer />
          </Portal>
        )}
      </Show>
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
      class="w-60 p-1"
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
          <Icon icon={ArrowDown01Icon} size={10} strokeWidth={2} />
        </button>
      )}
    >
      {(close) => (
        <>
          <Button
            type="button"
            size="xs"
            variant="ghost"
            class="w-full justify-start"
            disabled={props.disabled}
            onClick={() => {
              props.onNew();
              close();
            }}
          >
            <Icon icon={Add01Icon} size={12} strokeWidth={1.75} />
            New session
          </Button>
          <Show when={sessions().length}>
            <hr class="my-1 border-border" />
          </Show>
          <For each={sessions()} keyed={(item) => item.id}>
            {(item) => (
              <Show
                when={renaming() === item().id}
                fallback={
                  <div
                    class={cn(
                      "flex items-center rounded-md",
                      item().id === props.activeId && "bg-accent/40",
                    )}
                  >
                    <Button
                      type="button"
                      size="xs"
                      variant="ghost"
                      class="min-w-0 flex-1 justify-start rounded-md"
                      disabled={props.disabled}
                      onClick={() => {
                        props.onSelect(item().id);
                        close();
                      }}
                    >
                      <span class="truncate">{item().title || "New chat"}</span>
                    </Button>
                    <Button
                      type="button"
                      size="icon-xs"
                      variant="ghost"
                      aria-label={`Rename ${item().title}`}
                      disabled={props.disabled}
                      onClick={() => setRenaming(item().id)}
                    >
                      <Icon icon={Edit02Icon} size={11} strokeWidth={1.75} />
                    </Button>
                    <Button
                      type="button"
                      size="icon-xs"
                      variant="ghost"
                      aria-label={`Delete ${item().title}`}
                      disabled={props.disabled}
                      onClick={() => props.onRemove(item().id)}
                    >
                      <Icon icon={Delete02Icon} size={11} strokeWidth={1.75} />
                    </Button>
                  </div>
                }
              >
                <form
                  class="flex gap-1"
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
                    name="title"
                    aria-label="Session title"
                    value={item().title}
                    class="min-w-0 flex-1 rounded border border-border bg-background px-1 text-xs"
                  />
                  <Button type="submit" size="xs">
                    Save
                  </Button>
                </form>
              </Show>
            )}
          </For>
        </>
      )}
    </Popover>
  );
}
