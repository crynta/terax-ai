import { cn } from "@/core/utils";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { File01Icon, FolderOpenIcon } from "@hugeicons/core-free-icons";
import { createSignal, For, Show } from "solid-js";
import type { InsertCommand } from "./ChatMarkdown";
import { type ChatPart, record, string } from "./turnView";

const amber =
  "rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] text-amber-700 dark:text-amber-400";
const shellStreams = ["stdout", "stderr"] as const;

export function toolOutputError(output: ChatPart[string] | undefined) {
  const data = record(output);
  return (
    string(data?.error) ??
    (data?.ok === false ? (string(data.message) ?? "Tool failed") : undefined)
  );
}

const display = (value: ChatPart[string] | undefined) =>
  typeof value === "number" ? String(value) : string(value);

export function ToolOutput(props: {
  name: string;
  output: ChatPart[string];
  input?: ChatPart;
  insert?: InsertCommand;
  onError?: (error: unknown) => void;
}) {
  const output = () => record(props.output) ?? {};
  const renderToolOutput = () => {
    const data = output();
    const path = string(data.path);
    const error = toolOutputError(props.output);
    if (error)
      return (
        <p class="whitespace-pre-wrap wrap-anywhere text-destructive">
          {error}
        </p>
      );
    switch (props.name) {
      case "bash_run":
        return <BashRunOutput data={output()} />;
      case "suggest_command":
        return (
          <Show when={string(output().command)} keyed>
            {(command) => (
              <SuggestCommandCard
                command={command}
                explanation={string(output().explanation)}
                insert={props.insert}
                onError={props.onError}
              />
            )}
          </Show>
        );
      case "grep":
        return (
          <GrepOutput
            data={output()}
            inputPattern={string(props.input?.pattern)}
          />
        );
      case "glob": {
        const paths = data.hits ?? data.matches ?? data.paths;
        const matches = Array.isArray(paths)
          ? paths.flatMap(
              (hit) =>
                string(hit) ??
                string(record(hit)?.rel) ??
                string(record(hit)?.path) ??
                [],
            )
          : [];
        return (
          <Show when={matches.length} fallback={<Empty>No matches</Empty>}>
            <div class="max-h-60 overflow-auto rounded bg-muted/30 px-2 py-1 font-mono">
              <For each={matches.slice(0, 300)}>
                {(match) => (
                  <div class="truncate text-muted-foreground" title={match}>
                    {match}
                  </div>
                )}
              </For>
            </div>
            <Show when={data.truncated}>
              <span class={amber}>truncated</span>
            </Show>
          </Show>
        );
      }
      case "list_directory":
      case "read_file": {
        if (Array.isArray(data.entries)) {
          const entries = data.entries.flatMap((entry) => {
            const item = record(entry);
            const name = string(item?.name);
            return name
              ? [
                  {
                    name,
                    directory:
                      item?.kind === "directory" || item?.kind === "dir",
                  },
                ]
              : [];
          });
          return (
            <Show
              when={entries.length}
              fallback={<Empty>Empty directory</Empty>}
            >
              <div class="grid grid-cols-2 gap-x-3 gap-y-0.5 font-mono">
                <For
                  each={[
                    ...entries.filter((entry) => entry.directory),
                    ...entries.filter((entry) => !entry.directory),
                  ]}
                >
                  {(entry) => (
                    <div class="flex items-center gap-1.5 truncate">
                      <Icon
                        icon={entry.directory ? FolderOpenIcon : File01Icon}
                        size={11}
                        class="shrink-0 text-muted-foreground"
                      />
                      <span class="truncate" title={entry.name}>
                        {entry.name}
                        {entry.directory ? "/" : ""}
                      </span>
                    </div>
                  )}
                </For>
              </div>
            </Show>
          );
        }
        if (props.name === "list_directory")
          return <Empty>Empty directory</Empty>;
        const lines =
          string(data.content)?.split("\n").length ?? data.total_lines;
        return (
          <div class="font-mono">
            <Tick /> {data.unchanged ? "unchanged" : "read"}{" "}
            <Path value={path} />
            <Show when={typeof lines === "number"}>
              <span class="text-muted-foreground">
                {" "}
                ({lines} {lines === 1 ? "line" : "lines"}
                {typeof data.size === "number"
                  ? `, ${formatBytes(data.size)}`
                  : ""}
                )
              </span>
            </Show>
          </div>
        );
      }
      case "edit":
      case "multi_edit":
      case "write_file":
      case "create_directory":
        return (
          <div class="font-mono">
            <Tick />{" "}
            {props.name === "create_directory"
              ? "created"
              : props.name === "write_file"
                ? "wrote"
                : "edited"}{" "}
            <Path value={path} />
            <Show when={typeof data.replacements === "number"}>
              <span class="text-muted-foreground">
                {" "}
                ({data.replacements}{" "}
                {data.replacements === 1 ? "replacement" : "replacements"})
              </span>
            </Show>
            <Show
              when={
                typeof data.bytesWritten === "number" &&
                formatBytes(data.bytesWritten)
              }
            >
              {(size) => <span class="text-muted-foreground"> ({size()})</span>}
            </Show>
            <Show when={data.queued_for_plan_review}>
              <span class="text-muted-foreground"> · queued for review</span>
            </Show>
          </div>
        );
      case "bash_background":
        return (
          <div class="space-y-0.5 font-mono">
            <div>
              <Tick /> {display(data.handle)}{" "}
              <span class="text-muted-foreground">started</span>
            </div>
            <div class="truncate text-muted-foreground">
              {string(data.command)}
            </div>
          </div>
        );
      case "bash_logs":
        return (
          <>
            <div class="mb-1 flex items-center gap-1.5 font-mono text-muted-foreground">
              {data.exited ? "Exited" : "Running"}
              <ExitBadge code={data.exit_code} />
              <Show when={typeof data.dropped === "number" && data.dropped > 0}>
                <span class={amber}>{display(data.dropped)} bytes dropped</span>
              </Show>
            </div>
            <OutputText text={string(data.bytes)} empty="No new output" />
          </>
        );
      case "bash_list": {
        const processes: ChatPart[] = Array.isArray(data.processes)
          ? data.processes.flatMap<ChatPart>((item) => {
              const process = record(item);
              return process ? [process] : [];
            })
          : [];
        return (
          <Show
            when={processes.length}
            fallback={<Empty>No background processes</Empty>}
          >
            <div class="max-h-60 overflow-auto font-mono">
              <For each={processes}>
                {(process) => (
                  <div class="flex items-center gap-2 border-b border-border/30 py-1 last:border-b-0">
                    <span class="shrink-0 text-muted-foreground">
                      {display(process.handle)}
                    </span>
                    <span
                      class="min-w-0 flex-1 truncate"
                      title={string(process.cwd)}
                    >
                      {string(process.command)}
                    </span>
                    <Show
                      when={typeof process.exit_code === "number"}
                      fallback={
                        <span class="text-muted-foreground">
                          {process.exited ? "Exited" : "Running"}
                        </span>
                      }
                    >
                      <ExitBadge code={process.exit_code} />
                    </Show>
                  </div>
                )}
              </For>
            </div>
          </Show>
        );
      }
      case "bash_kill":
        return (
          <p class="font-mono">
            <Tick /> Stop requested for process {display(data.handle)}
          </p>
        );
      case "get_terminal_output":
        return (
          <OutputText
            text={string(data.output)}
            empty={string(data.note) ?? "No terminal output"}
          />
        );
      case "open_preview":
        return (
          <p class="font-mono">
            <Tick /> Preview opened <Path value={string(data.url)} />
          </p>
        );
      case "spawn_coding_agent":
        return (
          <p>
            <Tick /> {string(data.message) ?? "Agent started"}
          </p>
        );
      case "send_to_agent":
        return (
          <div class="space-y-1">
            <p>
              <Tick /> Follow-up sent{" "}
              <Show when={display(data.round)}>
                {(round) => (
                  <span class="text-muted-foreground">· Round {round()}</span>
                )}
              </Show>
            </p>
            <Show when={string(data.sent)}>
              {(sent) => <OutputText text={sent()} />}
            </Show>
          </div>
        );
      case "read_agent_output":
        return (
          <Show when={data.active} fallback={<Empty>No active agent</Empty>}>
            <p class="mb-1 text-muted-foreground">
              {string(data.phase)}
              <Show when={display(data.rounds)}>
                {(rounds) => (
                  <>
                    {" "}
                    · Round {rounds()}
                    {display(data.max_rounds)
                      ? ` of ${display(data.max_rounds)}`
                      : ""}
                  </>
                )}
              </Show>
            </p>
            <OutputText text={string(data.output)} empty="No agent output" />
          </Show>
        );
      case "run_subagent":
        return (
          <div class="space-y-1">
            <p class="text-muted-foreground">
              {string(data.description) ?? string(data.type)}
            </p>
            <OutputText
              text={string(data.summary)}
              empty="No subagent output"
            />
          </div>
        );
      case "todo_write":
        return (
          <p>
            <Tick /> Task list updated
            <Show when={display(data.count)}>
              {(count) => (
                <>
                  {" "}
                  · {count()} {data.count === 1 ? "item" : "items"}
                </>
              )}
            </Show>
            <Show when={string(data.inProgress)}>
              {(title) => (
                <span class="text-muted-foreground">
                  {" "}
                  · In progress: {title()}
                </span>
              )}
            </Show>
          </p>
        );
      default:
        return (
          <pre class="max-h-56 overflow-auto font-mono text-[10.5px] whitespace-pre-wrap wrap-anywhere">
            {typeof props.output === "string"
              ? props.output
              : JSON.stringify(props.output, null, 2)}
          </pre>
        );
    }
  };
  return <div class="px-2 pb-2">{renderToolOutput()}</div>;
}

function Tick() {
  return <span class="text-emerald-600 dark:text-emerald-400">✓</span>;
}

function Path(props: { value?: string }) {
  return (
    <Show when={props.value}>
      <span class="text-muted-foreground">· {props.value}</span>
    </Show>
  );
}

function Empty(props: { children: string }) {
  return <p class="italic text-muted-foreground">{props.children}</p>;
}

function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes}B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)}KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)}MB`;
}

function OutputText(props: { text?: string; empty?: string }) {
  return (
    <Show
      when={props.text}
      fallback={<Empty>{props.empty ?? "No output"}</Empty>}
    >
      <pre class="max-h-72 overflow-auto rounded bg-muted/40 p-2 font-mono leading-relaxed whitespace-pre-wrap wrap-anywhere">
        {props.text}
      </pre>
    </Show>
  );
}

function ExitBadge(props: { code?: ChatPart[string] }) {
  return (
    <Show when={typeof props.code === "number"}>
      <span
        class={cn(
          "rounded px-1.5 py-0.5 font-mono text-[10px]",
          props.code === 0
            ? "bg-emerald-500/15 text-emerald-700 dark:text-emerald-400"
            : "bg-destructive/15 text-destructive",
        )}
      >
        exit {display(props.code)}
      </span>
    </Show>
  );
}

function GrepOutput(props: { data: ChatPart; inputPattern?: string }) {
  const hits = () => (Array.isArray(props.data.hits) ? props.data.hits : []);
  const files = () =>
    typeof props.data.files_scanned === "number"
      ? props.data.files_scanned
      : undefined;
  const pattern = () => string(props.data.pattern) ?? props.inputPattern;
  return (
    <Show
      when={hits().length}
      fallback={
        <Empty>{`No matches${files() === undefined ? "" : ` · ${files()} files scanned`}`}</Empty>
      }
    >
      <div class="max-h-72 overflow-auto rounded bg-muted/30 font-mono">
        <For each={hits().slice(0, 200)}>
          {(item) => {
            const hit = record(item);
            const text = string(hit?.text) ?? "";
            const parts = () => {
              const query = pattern();
              return query
                ? text.split(
                    new RegExp(
                      `(${query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")})`,
                      "gi",
                    ),
                  )
                : [text];
            };
            return (
              <div class="flex gap-2 border-b border-border/30 px-2 py-1 last:border-b-0">
                <span class="shrink-0 text-muted-foreground">
                  {string(hit?.rel) ?? string(hit?.path)}:
                  {typeof hit?.line === "number" ? hit.line : "?"}
                </span>
                <span class="min-w-0 flex-1 truncate" title={text}>
                  <For each={parts()}>
                    {(part, i) => (
                      <Show when={i() % 2} fallback={part}>
                        <mark class="rounded bg-amber-500/30 px-0.5 text-foreground">
                          {part}
                        </mark>
                      </Show>
                    )}
                  </For>
                </span>
              </div>
            );
          }}
        </For>
      </div>
      <div class="flex items-center justify-between pt-1 text-[10px] text-muted-foreground">
        <span>
          {hits().length} {hits().length === 1 ? "hit" : "hits"}
          {files() !== undefined ? ` · ${files()} files scanned` : ""}
        </span>
        <Show when={props.data.truncated}>
          <span class={amber}>truncated</span>
        </Show>
      </div>
    </Show>
  );
}

function BashRunOutput(props: { data: ChatPart }) {
  const [picked, setPicked] = createSignal<(typeof shellStreams)[number]>();
  const text = (name: (typeof shellStreams)[number]) =>
    string(props.data[name]) ?? "";
  const stream = () =>
    picked() ?? (text("stdout") || !text("stderr") ? "stdout" : "stderr");
  return (
    <div class="space-y-1">
      <div class="flex items-center gap-1.5">
        <For each={shellStreams}>
          {(name) => (
            <button
              type="button"
              disabled={!text(name)}
              aria-pressed={stream() === name ? "true" : "false"}
              class={cn(
                "rounded px-1.5 py-0.5 font-mono text-[10px] disabled:opacity-40",
                stream() === name
                  ? "bg-foreground/10"
                  : "text-muted-foreground",
              )}
              onClick={() => setPicked(name)}
            >
              {name}
              <Show when={text(name)}>
                <span class="ml-1 text-muted-foreground">
                  {text(name).length}
                </span>
              </Show>
            </button>
          )}
        </For>
        <span class="flex-1" />
        <ExitBadge code={props.data.exit_code} />
        <Show when={props.data.timed_out}>
          <span class={amber}>timed out</span>
        </Show>
        <Show when={props.data.truncated}>
          <span class={amber}>truncated</span>
        </Show>
      </div>
      <pre class="max-h-72 overflow-auto rounded bg-muted/40 p-2 font-mono leading-relaxed whitespace-pre-wrap">
        {text(stream()) || " "}
      </pre>
      <Show when={string(props.data.cwd_after)}>
        {(cwd) => (
          <div class="font-mono text-[10px] text-muted-foreground">
            cwd → {cwd()}
          </div>
        )}
      </Show>
    </div>
  );
}

function SuggestCommandCard(props: {
  command: string;
  explanation?: string;
  insert?: InsertCommand;
  onError?: (error: unknown) => void;
}) {
  const [state, setState] = createSignal<"ready" | "pending" | "inserted">(
    "ready",
  );
  const insertCommand = async () => {
    const insert = props.insert;
    if (!insert || state() !== "ready") return;
    setState("pending");
    try {
      setState((await insert(props.command)) === false ? "ready" : "inserted");
    } catch (error) {
      setState("ready");
      props.onError?.(error);
    }
  };
  return (
    <div class="space-y-1.5">
      <Show when={props.explanation}>
        <p class="text-muted-foreground">{props.explanation}</p>
      </Show>
      <div class="flex items-stretch gap-1.5 overflow-hidden rounded bg-muted/40">
        <pre class="flex-1 overflow-auto p-2 font-mono leading-relaxed">
          {props.command}
        </pre>
        <Show when={props.insert}>
          <Button
            type="button"
            variant="ghost"
            size="xs"
            class="h-auto shrink-0 border-l border-border/60 px-2.5"
            disabled={state() !== "ready"}
            onClick={insertCommand}
          >
            {state() === "inserted" ? "Inserted" : "Insert into terminal"}
          </Button>
        </Show>
      </div>
    </div>
  );
}
