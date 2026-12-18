import { cn } from "@/core/utils";
import { estimateMessageHeight } from "@/features/chat/components/messageHeightEstimate";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { Spinner } from "@/ui/spinner";
import { StickToBottom, useStickToBottomContext } from "@/ui/stick-to-bottom";
import {
  AlertCircleIcon,
  ArrowDown01Icon,
  Cancel01Icon,
  FileEditIcon,
  FilePlusIcon,
  FilterIcon,
  FolderAddIcon,
  TerminalIcon,
  Tick02Icon,
  ToolsIcon,
} from "@hugeicons/core-free-icons";
import { createMemo, createSignal, For, Show } from "solid-js";
import { ChatMarkdown, type InsertCommand } from "./ChatMarkdown";
import { ToolOutput, toolOutputError } from "./ToolOutput";
import {
  basename,
  type ChatMessage,
  type ChatPart,
  lastIndex,
  record,
  string,
  toolName,
  userContent,
} from "./turnView";

const TOOL_META = {
  write_file: { label: "Write file", icon: FilePlusIcon },
  edit: { label: "Edit file", icon: FileEditIcon },
  multi_edit: { label: "Edit file (batch)", icon: FileEditIcon },
  create_directory: { label: "Create directory", icon: FolderAddIcon },
  grep: { label: "Search files", icon: FilterIcon },
  glob: { label: "Find files", icon: FilterIcon },
  suggest_command: { label: "Suggest command", icon: TerminalIcon },
  bash_run: { label: "Run shell command", icon: TerminalIcon },
  bash_background: { label: "Spawn background process", icon: TerminalIcon },
  bash_logs: { label: "Read background logs", icon: TerminalIcon },
  bash_list: { label: "List background processes", icon: TerminalIcon },
  bash_kill: { label: "Stop background process", icon: TerminalIcon },
  get_terminal_output: { label: "Read terminal output", icon: TerminalIcon },
  open_preview: { label: "Open preview", icon: ToolsIcon },
  spawn_coding_agent: { label: "Start coding agent", icon: ToolsIcon },
  send_to_agent: { label: "Send to coding agent", icon: ToolsIcon },
  read_agent_output: { label: "Read agent output", icon: ToolsIcon },
  run_subagent: { label: "Run subagent", icon: ToolsIcon },
  todo_write: { label: "Update task list", icon: ToolsIcon },
  read_file: { label: "Read file", icon: FileEditIcon },
  list_directory: { label: "List directory", icon: ToolsIcon },
} as const;

function toolMeta(name: string) {
  return Object.hasOwn(TOOL_META, name)
    ? TOOL_META[name as keyof typeof TOOL_META]
    : { label: name, icon: ToolsIcon };
}

export function ChatMessages(props: {
  onRunInTerminal?: InsertCommand;
  messages: ChatMessage[];
  busy: boolean;
  streamingId?: string;
  step?: string;
  approval?: ChatPart;
  approvalBusy: boolean;
  error?: string;
  loading: boolean;
  compacted?: number;
  hitStepCap?: boolean;
  onSuggest?: (text: string) => void;
  onContinue: () => void;
  onApprove: (id: string, approved: boolean) => void;
  onDismissCompaction: () => void;
  onDismissError: () => void;
  onError: (error: unknown) => void;
  onRetry?: () => void;
}) {
  return (
    <StickToBottom
      class="relative min-h-0 flex-1 overflow-hidden"
      initial="smooth"
      resize="smooth"
      role="log"
      aria-label="Conversation"
      aria-live="off"
    >
      <StickToBottom.Content class="flex min-h-full flex-col gap-5 p-3">
        <Show
          when={props.messages.length || props.busy || props.loading}
          fallback={
            <Show
              when={props.onSuggest}
              fallback={
                <div class="flex flex-1 flex-col items-center justify-center gap-1 p-8 text-center">
                  <h3 class="text-sm font-medium">Ask Terax anything</h3>
                  <p class="text-sm text-muted-foreground">
                    Explain command output, fix errors, generate snippets, or
                    run a task.
                  </p>
                </div>
              }
            >
              <EmptyMiniChat onSuggest={(text) => props.onSuggest?.(text)} />
            </Show>
          }
        >
          <Show
            when={props.loading && props.messages.length === 0 && !props.busy}
          >
            <p class="flex flex-1 items-center justify-center text-[11px] text-muted-foreground">
              Loading sessions…
            </p>
          </Show>
          <For each={props.messages} keyed={(message) => message.id}>
            {(message, index) => (
              <RenderedMessage
                message={message()}
                deferred={index() < props.messages.length - 2}
                streaming={message().id === props.streamingId}
                pendingCallId={string(props.approval?.toolCallId)}
                onError={props.onError}
                onRunInTerminal={props.onRunInTerminal}
              />
            )}
          </For>
          <Show when={props.approval}>
            {(part) => (
              <Approval
                part={part()}
                busy={props.approvalBusy}
                onApprove={props.onApprove}
              />
            )}
          </Show>
          <Show when={props.busy && !props.approval && !props.streamingId}>
            <div
              role="status"
              class="flex items-center gap-2 text-xs text-muted-foreground"
            >
              <Spinner aria-hidden="true" />
              <span class="truncate">{props.step ?? "Thinking…"}</span>
            </div>
          </Show>
        </Show>
        <Show when={props.compacted}>
          <p class="rounded-md border border-border px-2.5 py-2 text-[11px] text-muted-foreground">
            Older messages were trimmed to fit the context window.
            <button
              type="button"
              class="ml-2 underline"
              onClick={props.onDismissCompaction}
            >
              Dismiss
            </button>
          </p>
        </Show>
        <Show when={props.hitStepCap && !props.busy}>
          <div class="flex items-center justify-between rounded-md border border-border px-2.5 py-2 text-[11px] text-muted-foreground">
            The assistant reached its step limit.
            <Button
              type="button"
              size="xs"
              variant="outline"
              onClick={props.onContinue}
            >
              Continue
            </Button>
          </div>
        </Show>
        <Show when={props.error}>
          <div
            role="alert"
            class="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
          >
            <div class="font-medium">Request failed.</div>
            <div class="mt-0.5 whitespace-pre-wrap wrap-anywhere leading-relaxed opacity-90">
              {props.error}
            </div>
            <div class="mt-1 flex gap-2">
              <Show when={props.onRetry && !props.busy}>
                <button
                  type="button"
                  onClick={() => props.onRetry?.()}
                  class="underline"
                >
                  Retry
                </button>
              </Show>
              <button
                type="button"
                onClick={props.onDismissError}
                class="underline opacity-80 hover:opacity-100"
              >
                Dismiss
              </button>
            </div>
          </div>
        </Show>
      </StickToBottom.Content>
      <ScrollButton />
    </StickToBottom>
  );
}

const SUGGESTIONS = [
  {
    text: "Explain the last error in the terminal.",
    label: "Explain the last error",
    hint: "Read the terminal buffer",
    icon: AlertCircleIcon,
  },
  {
    text: "Give me a command to ",
    label: "Generate a command",
    hint: "Tell me what you want to do",
    icon: TerminalIcon,
  },
  {
    text: "Summarize what just happened in the terminal.",
    label: "Summarize buffer",
    hint: "Recap recent activity",
    icon: FilterIcon,
  },
];

function EmptyMiniChat(props: { onSuggest: (text: string) => void }) {
  return (
    <div class="flex flex-1 flex-col items-center justify-center gap-6 px-8 py-10 text-center">
      <img src="/logo.png" alt="Terax" class="size-14 opacity-90" />
      <div class="space-y-1.5">
        <p class="text-[14px] font-semibold tracking-tight">
          Ask Terax anything
        </p>
        <p class="max-w-72 text-[11.5px] leading-relaxed text-muted-foreground">
          Terax sees the active terminal — cwd, recent commands, and output.
        </p>
      </div>
      <div class="flex w-full flex-col gap-2.5">
        <For each={SUGGESTIONS}>
          {(suggestion) => (
            <button
              type="button"
              class="group flex items-center gap-2.5 rounded-lg border border-border bg-card/70 px-2.5 py-2 text-left hover:bg-muted/50"
              onClick={() => props.onSuggest(suggestion.text)}
            >
              <span class="flex size-7 shrink-0 items-center justify-center rounded-md bg-muted/70 text-muted-foreground group-hover:bg-foreground/5 group-hover:text-foreground">
                <Icon icon={suggestion.icon} size={14} strokeWidth={1.75} />
              </span>
              <span class="min-w-0">
                <span class="block truncate text-[11.5px] font-medium">
                  {suggestion.label}
                </span>
                <span class="block truncate text-[10.5px] text-muted-foreground">
                  {suggestion.hint}
                </span>
              </span>
            </button>
          )}
        </For>
      </div>
    </div>
  );
}

function ScrollButton() {
  const follow = useStickToBottomContext();
  return (
    <Show when={!follow.isAtBottom()}>
      <Button
        class="absolute bottom-3 left-1/2 size-7 -translate-x-1/2 rounded-full border-border/50 bg-background/90 shadow-md backdrop-blur"
        type="button"
        variant="outline"
        size="icon"
        aria-label="Scroll to bottom"
        onClick={() => void follow.scrollToBottom()}
      >
        <Icon icon={ArrowDown01Icon} size={13} strokeWidth={2} />
      </Button>
    </Show>
  );
}

function RenderedMessage(props: {
  onRunInTerminal?: InsertCommand;
  message: ChatMessage;
  deferred: boolean;
  streaming: boolean;
  pendingCallId?: string;
  onError: (error: unknown) => void;
}) {
  const user = () => props.message.role === "user";
  const content = createMemo(() =>
    user() ? userContent(props.message.parts) : undefined,
  );
  const liveText = createMemo(() =>
    lastIndex(props.message.parts, (part) => part.type === "text"),
  );
  const groups = createMemo(() => groupParts(props.message.parts));
  const reservedHeight = createMemo(() =>
    props.deferred
      ? estimateMessageHeight({
          role: props.message.role,
          parts: groups().map(({ parts: [part] }) => ({
            type: string(part.type) ?? "",
            text: part.text,
          })),
        })
      : undefined,
  );
  return (
    <div
      data-message-role={props.message.role}
      class={cn(
        "group flex w-full flex-col gap-2",
        user() && "ml-auto max-w-[85%] items-end justify-end",
        props.deferred && "terax-chat-item",
      )}
      style={
        props.deferred
          ? { "contain-intrinsic-size": `auto ${reservedHeight()}px` }
          : undefined
      }
    >
      <Show
        when={content()}
        fallback={
          <div class="flex w-full min-w-0 flex-col gap-2 text-[12px] leading-relaxed select-text">
            <For each={groups()} keyed={(group) => group.index}>
              {(group) => (
                <Show
                  when={group().parts.length > 1}
                  fallback={
                    <AssistantPart
                      part={group().parts[0]}
                      streaming={
                        props.streaming && group().index === liveText()
                      }
                      pendingCallId={props.pendingCallId}
                      onError={props.onError}
                      onRunInTerminal={props.onRunInTerminal}
                    />
                  }
                >
                  <ReadGroup parts={group().parts} />
                </Show>
              )}
            </For>
          </div>
        }
      >
        {(userContent) => (
          <div class="flex w-fit min-w-0 max-w-full flex-col gap-2 overflow-hidden rounded-2xl rounded-br-sm bg-muted/70 px-3 py-2 text-[12px] leading-relaxed select-text">
            <Show when={userContent().chips.length}>
              <div class="flex flex-wrap gap-1">
                <For each={userContent().chips}>
                  {(chip) => (
                    <span class="rounded border border-border/50 bg-background/60 px-1.5 py-0.5 text-[10.5px] text-muted-foreground">
                      {chip}
                    </span>
                  )}
                </For>
              </div>
            </Show>
            <Show when={userContent().text}>
              <p class="whitespace-pre-wrap wrap-break-word">
                {userContent().text}
              </p>
            </Show>
            <For each={props.message.parts}>
              {(part) => {
                const url = string(part.url);
                const mediaType = string(part.mediaType);
                return part.type === "file" &&
                  mediaType &&
                  /^image\/(?:png|jpeg|gif|webp|bmp|avif)$/i.test(mediaType) &&
                  url?.startsWith(`data:${mediaType};base64,`) ? (
                  <img
                    src={url}
                    alt={string(part.filename) ?? "Attached image"}
                    class="max-h-40 rounded-md object-contain"
                  />
                ) : null;
              }}
            </For>
          </div>
        )}
      </Show>
    </div>
  );
}

function groupParts(parts: ChatPart[]) {
  const groups: { index: number; parts: ChatPart[] }[] = [];
  const reasoning: string[] = [];
  const completedRead = (part: ChatPart) =>
    toolName(part) === "read_file" &&
    part.state === "output-available" &&
    !part.errorText &&
    !toolOutputError(part.output);
  for (let index = 0; index < parts.length; index++) {
    const part = parts[index];
    if (part.type === "reasoning") {
      const text = string(part.text);
      if (text?.trim()) reasoning.push(text);
      continue;
    }
    const last = groups.at(-1);
    if (last && completedRead(last.parts[0]) && completedRead(part))
      last.parts.push(part);
    else groups.push({ index, parts: [part] });
  }
  // Keep the disclosure mounted as interleaved deltas arrive. The original
  // indices still identify the streamed answer and tools, and history stays intact.
  if (reasoning.length) {
    groups.unshift({
      index: -1,
      parts: [{ type: "reasoning", text: reasoning.join("\n\n") }],
    });
  }
  return groups;
}

function ReadGroup(props: { parts: ChatPart[] }) {
  const paths = createMemo(() => {
    const files = props.parts.flatMap((part) => {
      const path = string(record(part.input)?.path);
      return path ? [path] : [];
    });
    return [...new Set(files)];
  });
  const count = () => paths().length || props.parts.length;
  return (
    <details class="group/read rounded-md border border-border/50 bg-card/50">
      <summary class="flex cursor-pointer list-none items-center gap-2 px-2 py-1.5 text-xs [&::-webkit-details-marker]:hidden">
        <Icon
          icon={ArrowDown01Icon}
          size={11}
          strokeWidth={2}
          class="shrink-0 text-muted-foreground group-open/read:rotate-180"
        />
        <Icon
          icon={FileEditIcon}
          size={13}
          strokeWidth={1.75}
          class="shrink-0 text-muted-foreground"
        />
        <span class="font-medium">Read</span>
        <span class="shrink-0 text-[11px] text-muted-foreground">
          {count()} {count() === 1 ? "file" : "files"}
        </span>
        <span class="truncate font-mono text-[11px] text-muted-foreground group-open/read:invisible">
          {paths().length ? `· ${paths().map(basename).join(", ")}` : null}
        </span>
      </summary>
      <ul class="border-t border-border/30 px-2 py-1.5">
        <For each={paths()}>
          {(path) => (
            <li
              class="truncate font-mono text-[11px] text-muted-foreground"
              title={path}
            >
              <span class="text-foreground">{basename(path)}</span> {path}
            </li>
          )}
        </For>
      </ul>
    </details>
  );
}

function AssistantPart(props: {
  onRunInTerminal?: InsertCommand;
  part: ChatPart;
  streaming: boolean;
  pendingCallId?: string;
  onError: (error: unknown) => void;
}) {
  const name = () => toolName(props.part);
  return (
    <>
      <Show when={props.part.type === "text"}>
        <ChatMarkdown
          text={string(props.part.text) ?? ""}
          streaming={props.streaming}
          onError={props.onError}
          onRunInTerminal={props.onRunInTerminal}
        />
      </Show>
      <Show when={props.part.type === "reasoning" && string(props.part.text)}>
        {(text) => <Reasoning text={text()} />}
      </Show>
      <Show
        when={
          name() &&
          (!props.pendingCallId ||
            props.part.toolCallId !== props.pendingCallId)
        }
      >
        <ToolRow
          name={name() ?? ""}
          part={props.part}
          insert={props.onRunInTerminal}
          onError={props.onError}
        />
      </Show>
    </>
  );
}

function Reasoning(props: { text: string }) {
  const [open, setOpen] = createSignal(false);
  return (
    <details
      class="text-[11px] text-muted-foreground"
      onToggle={(event) => setOpen(event.currentTarget.open)}
    >
      <summary class="cursor-pointer">Reasoning</summary>
      <Show when={open()}>
        <div class="mt-1 border-l border-border pl-2">
          <ChatMarkdown text={props.text} />
        </div>
      </Show>
    </details>
  );
}

function ToolRow(props: {
  part: ChatPart;
  name: string;
  insert?: InsertCommand;
  onError?: (error: unknown) => void;
}) {
  const [expanded, setExpanded] = createSignal<boolean>();
  const input = () => record(props.part.input);
  const output = () => record(props.part.output);
  const error = () =>
    string(props.part.errorText) ?? toolOutputError(props.part.output);
  const open = () =>
    expanded() ??
    (Boolean(error()) ||
      props.name === "list_directory" ||
      props.name === "suggest_command");
  const path = () => string(input()?.path);
  const summary = () => {
    const file = path();
    const args = input();
    return file
      ? basename(file)
      : (string(args?.command) ??
          string(args?.pattern) ??
          string(args?.url) ??
          string(args?.description));
  };
  const state = () => {
    switch (props.part.state) {
      case "input-streaming":
        return "Preparing";
      case "input-available":
        return "Running";
      case "approval-requested":
        return "Approval requested";
      case "approval-responded":
        return "Approval recorded";
      case "output-denied":
        return "Denied";
      case "output-error":
        return "Failed";
      default:
        return error() ? "Failed" : (string(output()?.status) ?? "Completed");
    }
  };
  return (
    <details
      class="rounded-md border border-border/50 text-[11px]"
      open={open()}
      onToggle={(event) => setExpanded(event.currentTarget.open)}
    >
      <summary class="flex cursor-pointer list-none items-center gap-2 px-2 py-1.5 [&::-webkit-details-marker]:hidden">
        <Icon
          icon={toolMeta(props.name).icon}
          size={12}
          class="shrink-0 text-muted-foreground"
        />
        <span class="shrink-0">{toolMeta(props.name).label}</span>
        <Show when={summary()}>
          {(value) => (
            <span
              class="truncate font-mono text-muted-foreground"
              title={path() ?? value()}
            >
              {value()}
            </span>
          )}
        </Show>
        <span class="ml-auto shrink-0 text-muted-foreground">{state()}</span>
      </summary>
      <Show when={open()}>
        <Show when={props.part.input !== undefined}>
          <div class="border-t border-border/50 px-2 py-1 text-muted-foreground">
            Input
          </div>
          <Payload value={props.part.input} />
        </Show>
        <Show
          when={error()}
          fallback={
            <Show when={props.part.output !== undefined}>
              <div class="border-t border-border/50 px-2 py-1 text-muted-foreground">
                Output
              </div>
              <ToolOutput
                name={props.name}
                output={props.part.output}
                input={input()}
                insert={props.insert}
                onError={props.onError}
              />
            </Show>
          }
        >
          <p class="whitespace-pre-wrap wrap-anywhere px-2 pb-2 text-destructive">
            {error()}
          </p>
        </Show>
      </Show>
    </details>
  );
}

function Payload(props: { value: ChatPart[string] | undefined }) {
  return (
    <pre class="max-h-56 overflow-auto px-2 pb-2 font-mono text-[10.5px]">
      {typeof props.value === "string"
        ? props.value
        : JSON.stringify(props.value, null, 2)}
    </pre>
  );
}

function Approval(props: {
  part: ChatPart;
  busy: boolean;
  onApprove: (id: string, approved: boolean) => void;
}) {
  const [showInput, setShowInput] = createSignal(false);
  const id = () => string(record(props.part.approval)?.id);
  const name = () => toolName(props.part) ?? "Tool";
  const input = () => record(props.part.input);
  const command = () => string(input()?.command);
  const path = () => string(input()?.path);
  const respond = (approved: boolean) => {
    const approvalId = id();
    if (approvalId) props.onApprove(approvalId, approved);
  };
  return (
    <div class="rounded-lg border border-border bg-card shadow-sm">
      <div class="flex items-center gap-2 border-b border-border/60 px-3 py-2">
        <span class="terax-attention-pulse size-1.5 shrink-0 rounded-full bg-amber-500" />
        <Icon
          icon={toolMeta(name()).icon}
          size={13}
          strokeWidth={1.75}
          class="shrink-0 text-muted-foreground"
        />
        <span class="text-[12px] font-medium">{toolMeta(name()).label}</span>
        <span class="ml-auto text-[10px] text-muted-foreground">
          needs approval
        </span>
      </div>
      <div class="space-y-1.5 px-3 py-2.5">
        <Show
          when={command()}
          fallback={
            <Show when={path()} fallback={<Payload value={props.part.input} />}>
              <p class="font-mono text-[11px] text-muted-foreground">
                {path()}
              </p>
            </Show>
          }
        >
          <Show when={string(input()?.cwd)}>
            <p class="font-mono text-[10.5px] text-muted-foreground">
              {string(input()?.cwd)}
            </p>
          </Show>
          <pre class="max-h-40 overflow-auto rounded-md bg-muted/60 p-2 font-mono text-[11px] leading-relaxed">
            {command()}
          </pre>
        </Show>
        <Show when={props.part.input !== undefined}>
          <details
            class="rounded-md border border-border/50"
            onToggle={(event) => setShowInput(event.currentTarget.open)}
          >
            <summary class="cursor-pointer px-2 py-1 text-[10.5px] text-muted-foreground">
              Inspect tool input
            </summary>
            <Show when={showInput()}>
              <Payload value={props.part.input} />
            </Show>
          </details>
        </Show>
      </div>
      <div class="flex justify-end gap-1.5 border-t border-border/60 px-3 py-2">
        <Button
          type="button"
          size="xs"
          variant="ghost"
          disabled={props.busy || !id()}
          onClick={() => respond(false)}
        >
          <Icon icon={Cancel01Icon} size={12} strokeWidth={2} />
          Deny
        </Button>
        <Button
          type="button"
          size="xs"
          disabled={props.busy || !id()}
          onClick={() => respond(true)}
        >
          <Icon icon={Tick02Icon} size={12} strokeWidth={2} />
          Approve
        </Button>
      </div>
    </div>
  );
}
