import type { Settings_Serialize } from "@/core/commands";
import { useTopic } from "@/core/state";
import { ChromePopover } from "@/features/header/ChromePopover";
import { shortcutLabel } from "@/features/shortcuts/shortcuts";
import { Icon } from "@/ui/Icon";
import { toast } from "@/ui/toast";
import { homeRelativePath } from "@shared/lib/homeRelativePath";
import "@shared/modules/terminal/block/block.css";
import {
  ArrowDown01Icon,
  ArrowUp01Icon,
  Cancel01Icon,
  Clock01Icon,
  CommandLineIcon,
  ComputerTerminal02Icon,
  Copy01Icon,
  MoreHorizontalIcon,
  Refresh01Icon,
  Search01Icon,
  SparklesIcon,
} from "@hugeicons/core-free-icons";
import type {
  BlockMatch,
  PositionedBlock,
  VisibleBlocks,
} from "@shared/modules/terminal/block/lib/blockTypes";
import { capAttachOutput } from "@shared/modules/terminal/block/lib/outputCap";
import {
  ensureGhosttyBlocks,
  type GhosttyBlockSession,
  type WatermarkState,
} from "@shared/modules/terminal/ghostty/ghosttyBlockSessions";
import {
  ghosttyBlockCellHeight,
  submitToGhosttySession,
} from "@shared/modules/terminal/ghostty/ghosttySession";
import { writeTerminalClipboard } from "@shared/modules/terminal/lib/terminalClipboard";
import { isTauri } from "@tauri-apps/api/core";
import { homeDir } from "@tauri-apps/api/path";
import {
  type Accessor,
  createEffect,
  createSignal,
  For,
  flush,
  onSettled,
  Show,
  untrack,
} from "solid-js";

const EMPTY: VisibleBlocks = { blocks: [], sticky: null, generation: 0 };

function formatDuration(ms: number): string | null {
  if (!Number.isFinite(ms) || ms <= 0) return null;
  if (ms < 1000) return `${ms}ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(ms < 10_000 ? 1 : 0)}s`;
  if (ms < 3_600_000) {
    const minutes = Math.floor(ms / 60_000);
    const seconds = Math.round((ms % 60_000) / 1000);
    return seconds ? `${minutes}m ${seconds}s` : `${minutes}m`;
  }
  const hours = Math.floor(ms / 3_600_000);
  const minutes = Math.round((ms % 3_600_000) / 60_000);
  return minutes ? `${hours}h ${minutes}m` : `${hours}h`;
}

function formatTime(ms: number): string {
  const date = new Date(ms);
  const hour = String(date.getHours()).padStart(2, "0");
  const minute = String(date.getMinutes()).padStart(2, "0");
  return `${hour}:${minute}`;
}

function sameBlock(
  a: PositionedBlock | null,
  b: PositionedBlock | null,
): boolean {
  return (
    a === b ||
    (!!a &&
      !!b &&
      a.id === b.id &&
      a.command === b.command &&
      a.canRerun === b.canRerun &&
      a.cwd === b.cwd &&
      a.exitCode === b.exitCode &&
      a.running === b.running &&
      a.ok === b.ok &&
      a.startedAt === b.startedAt &&
      a.finishedAt === b.finishedAt &&
      a.top === b.top &&
      a.bottom === b.bottom &&
      a.headerTop === b.headerTop)
  );
}

function sameViewport(a: VisibleBlocks, b: VisibleBlocks) {
  return (
    a.generation === b.generation &&
    sameBlock(a.sticky, b.sticky) &&
    a.blocks.length === b.blocks.length &&
    a.blocks.every((block, index) => sameBlock(block, b.blocks[index]))
  );
}

function copy(text: string, message: string) {
  void writeTerminalClipboard(text).then(
    () => toast.success(message),
    () => {},
  );
}

let homeDirectory: Promise<string | null> | undefined;
function getHomeDirectory() {
  homeDirectory ??= homeDir()
    .then((home) => home.replace(/\\/g, "/").replace(/\/+$/, ""))
    .catch(() => null);
  return homeDirectory;
}

export default function TerminalBlockOverlay(props: {
  leafId: number;
  visible: boolean;
  onAttachToChat?: (text: string) => void;
}) {
  const leafId = untrack(() => props.leafId);
  const state = ensureGhosttyBlocks(leafId);
  const [viewport, setViewport] = createSignal(EMPTY);
  const [prompt, setPrompt] = createSignal(false);
  const [searchId, setSearchId] = createSignal<string>();
  const [home, setHome] = createSignal<string | null>(null);
  let last = EMPTY;

  onSettled(() => {
    let active = true;
    void getHomeDirectory().then((directory) => {
      if (active) setHome(directory);
    });
    const updateMode = () => setPrompt(state.getMode() === "prompt");
    const unsubscribeMode = state.subscribeMode(updateMode);
    updateMode();
    const updateViewport = () => {
      const next =
        state.controller?.visibleBlocks(ghosttyBlockCellHeight(leafId)) ??
        EMPTY;
      if (sameViewport(last, next)) return false;
      if (last.generation !== next.generation) setSearchId(undefined);
      last = next;
      setViewport(next);
      return true;
    };
    const unsubscribeViewport = state.subscribeViewport(() => {
      // Commit changed chrome in the frame that draws its terminal cells.
      if (updateViewport()) flush();
    });
    updateViewport();
    return () => {
      active = false;
      unsubscribeMode();
      unsubscribeViewport();
    };
  });

  const clear = () => state.controller?.clearSearch();
  const closeSearch = () => {
    clear();
    setSearchId(undefined);
  };
  const restoreFocus = () => {
    if (state.getMode() === "prompt") state.focus?.();
  };
  createEffect(
    () => props.visible,
    (visible) => {
      if (!visible && searchId() !== undefined) closeSearch();
    },
  );

  const toolbar = {
    prompt,
    state,
    onRunAgain: (command: string) => submitToGhosttySession(leafId, command),
    onSearch: (id: string) => {
      clear();
      setSearchId(id);
    },
    onRestoreFocus: restoreFocus,
    get onAttachToChat() {
      return props.onAttachToChat;
    },
  };

  return (
    <>
      <Watermark state={state} />
      <Show when={props.visible}>
        <div class="pointer-events-none absolute inset-0 z-10 overflow-hidden">
          <For each={viewport().blocks} keyed={(block) => block.id}>
            {(block) => (
              <Show when={!block().running}>
                <div
                  class={{ "bt-divider": true, "bt-divider-fail": !block().ok }}
                  style={{ top: `${block().bottom}px` }}
                />
                <div class="bt-bar" style={{ top: `${block().headerTop}px` }}>
                  <span class="bt-head-meta">
                    <Show when={block().cwd}>
                      <span class="bt-cwd">
                        {homeRelativePath(block().cwd, home())}
                      </span>
                    </Show>
                    <span class="bt-clock">
                      <Icon icon={Clock01Icon} size={11} strokeWidth={1.75} />
                      {formatTime(block().startedAt)}
                    </span>
                  </span>
                  <Toolbar block={block} {...toolbar} />
                </div>
              </Show>
            )}
          </For>
          <Show when={viewport().sticky}>
            {(block) => (
              <div class="bt-sticky">
                <Icon
                  class="bt-sticky-icon"
                  icon={CommandLineIcon}
                  size={12}
                  strokeWidth={1.75}
                />
                <span class="bt-sticky-cmd">
                  {block().command || "command"}
                </span>
                <Toolbar block={block} {...toolbar} />
              </div>
            )}
          </Show>
          <Show when={searchId()} keyed>
            {(id) => (
              <BlockSearch
                clearSearch={clear}
                searchBlock={(query, signal) =>
                  state.controller?.searchBlock(id, query, signal) ??
                  Promise.resolve([])
                }
                revealMatch={(match) => state.controller?.revealMatch(match)}
                onClose={() => {
                  closeSearch();
                  restoreFocus();
                }}
              />
            )}
          </Show>
        </div>
      </Show>
    </>
  );
}

function Toolbar(props: {
  block: Accessor<PositionedBlock>;
  prompt: Accessor<boolean>;
  state: GhosttyBlockSession;
  onRunAgain: (command: string) => void;
  onSearch: (id: string) => void;
  onRestoreFocus: () => void;
  onAttachToChat?: (text: string) => void;
}) {
  const duration = () => {
    const block = props.block();
    return block.running
      ? null
      : formatDuration(block.finishedAt - block.startedAt);
  };
  const canRunAgain = () => !props.block().running && props.block().canRerun;
  const withOutput = (action: (output: string) => void) => {
    const output = props.state.controller?.readOutputById(props.block().id);
    if (output instanceof Promise) {
      void output.then(
        (value) => {
          if (value !== null) action(value);
        },
        () => toast.error("Could not read this block"),
      );
    } else {
      action(output ?? "");
    }
  };

  return (
    <div class="bt-tools">
      <Show
        when={
          !props.block().running &&
          !props.block().ok &&
          props.block().exitCode !== null
        }
      >
        <span class="bt-exit">exit {props.block().exitCode}</span>
      </Show>
      <Show when={duration()}>
        {(text) => <span class="bt-dur">{text()}</span>}
      </Show>
      <Show when={canRunAgain()}>
        <button
          type="button"
          title="Run again"
          class="bt-btn"
          disabled={!props.prompt()}
          onClick={() => props.onRunAgain(props.block().command)}
        >
          <Icon icon={Refresh01Icon} size={12.5} strokeWidth={1.75} />
        </button>
      </Show>
      <ChromePopover
        label="Block actions"
        align="end"
        menu
        class="min-w-44 p-1"
        restoreFocus={props.onRestoreFocus}
        trigger={(trigger) => (
          <button
            type="button"
            title="Block actions"
            class="bt-btn"
            aria-haspopup="menu"
            aria-expanded={trigger.open() ? "true" : "false"}
            aria-controls={trigger.open() ? trigger.id : undefined}
            onClick={trigger.toggle}
          >
            <Icon icon={MoreHorizontalIcon} size={14} strokeWidth={1.75} />
          </button>
        )}
      >
        {(close) => {
          const select = (action: () => void) => {
            close();
            action();
          };
          return (
            <>
              <MenuItem
                icon={Refresh01Icon}
                label="Run again"
                disabled={!canRunAgain() || !props.prompt()}
                onClick={() =>
                  select(() => props.onRunAgain(props.block().command))
                }
              />
              <MenuItem
                icon={Copy01Icon}
                label="Copy command"
                disabled={!props.block().command}
                onClick={() =>
                  select(() => copy(props.block().command, "Command copied"))
                }
              />
              <MenuItem
                icon={ComputerTerminal02Icon}
                label="Copy output"
                onClick={() =>
                  select(() =>
                    withOutput((output) => {
                      if (output) copy(output, "Output copied");
                    }),
                  )
                }
              />
              <MenuItem
                icon={Copy01Icon}
                label="Copy command and output"
                onClick={() =>
                  select(() => {
                    const command = props.block().command;
                    withOutput((output) =>
                      copy(`$ ${command}\n${output}`, "Block copied"),
                    );
                  })
                }
              />
              <MenuItem
                icon={SparklesIcon}
                label="Attach to AI chat"
                disabled={!props.onAttachToChat}
                onClick={() =>
                  select(() => {
                    const command = props.block().command;
                    withOutput((output) => {
                      const capped = capAttachOutput(output);
                      props.onAttachToChat?.(
                        capped ? `$ ${command}\n${capped}` : `$ ${command}`,
                      );
                    });
                  })
                }
              />
              <MenuItem
                icon={Search01Icon}
                label="Find in block"
                onClick={() => select(() => props.onSearch(props.block().id))}
              />
            </>
          );
        }}
      </ChromePopover>
    </div>
  );
}

function MenuItem(props: {
  icon: typeof Copy01Icon;
  label: string;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      role="menuitem"
      class="flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-xs outline-none hover:bg-accent focus:bg-accent disabled:opacity-50"
      disabled={props.disabled}
      onClick={props.onClick}
    >
      <Icon icon={props.icon} size={13} strokeWidth={1.75} />
      {props.label}
    </button>
  );
}

function BlockSearch(props: {
  clearSearch: () => void;
  searchBlock(query: string, signal: AbortSignal): Promise<BlockMatch[]>;
  revealMatch(match: BlockMatch): void;
  onClose(): void;
}) {
  const [matches, setMatches] = createSignal<BlockMatch[]>([]);
  const [index, setIndex] = createSignal(0);
  const [pending, setPending] = createSignal(false);
  let input!: HTMLInputElement;
  let search: AbortController | undefined;

  onSettled(() => {
    input.focus();
    return () => search?.abort();
  });
  const run = (query: string) => {
    search?.abort();
    props.clearSearch();
    setMatches([]);
    setIndex(0);
    setPending(!!query);
    if (!query) return;
    const controller = new AbortController();
    search = controller;
    void props.searchBlock(query, controller.signal).then(
      (found) => {
        if (controller.signal.aborted) return;
        setPending(false);
        setMatches(found);
        if (found[0]) props.revealMatch(found[0]);
      },
      () => {
        if (controller.signal.aborted) return;
        setPending(false);
        toast.error("Could not search this block");
      },
    );
  };
  const navigate = (direction: -1 | 1) => {
    const found = matches();
    if (!found.length) return;
    const next = (index() + direction + found.length) % found.length;
    setIndex(next);
    props.revealMatch(found[next]);
  };

  return (
    <div class="bt-search pointer-events-auto">
      <Icon icon={Search01Icon} size={12} strokeWidth={1.75} />
      <input
        ref={input}
        class="bt-search-input"
        aria-label="Find in block"
        placeholder="Find in block"
        onInput={(event) => run(event.currentTarget.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            navigate(event.shiftKey ? -1 : 1);
          } else if (event.key === "Escape") {
            event.preventDefault();
            props.onClose();
          }
        }}
      />
      <span class="bt-search-count">
        {pending()
          ? "Searching"
          : matches().length
            ? `${index() + 1}/${matches().length}`
            : "0"}
      </span>
      <SearchButton
        title="Previous"
        icon={ArrowUp01Icon}
        onClick={() => navigate(-1)}
      />
      <SearchButton
        title="Next"
        icon={ArrowDown01Icon}
        onClick={() => navigate(1)}
      />
      <SearchButton title="Close" icon={Cancel01Icon} onClick={props.onClose} />
    </div>
  );
}

function SearchButton(props: {
  title: string;
  icon: typeof Copy01Icon;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      title={props.title}
      onClick={props.onClick}
      class="bt-btn"
    >
      <Icon icon={props.icon} size={13} strokeWidth={1.75} />
    </button>
  );
}

function Watermark(props: { state: GhosttyBlockSession }) {
  const topic = isTauri()
    ? (useTopic("settings") as { value?: Settings_Serialize })
    : undefined;
  const [status, setStatus] = createSignal<WatermarkState>("hidden");
  const [gone, setGone] = createSignal(false);
  createEffect(gone, (removed) => {
    if (removed) return;
    const update = () => setStatus(props.state.watermark());
    const unsubscribe = props.state.subscribeContent(update);
    update();
    return unsubscribe;
  });
  createEffect(status, (next) => {
    if (next !== "dead") return;
    const timeout = setTimeout(() => setGone(true), 600);
    return () => clearTimeout(timeout);
  });

  return (
    <Show when={!gone()}>
      <div
        aria-hidden="true"
        class={[
          "pointer-events-none absolute inset-0 z-[5] flex select-none flex-col items-center justify-center gap-8",
          "transition-[opacity,transform] duration-500 ease-out",
          status() === "visible"
            ? "translate-y-0 opacity-100"
            : "translate-y-2 opacity-0",
        ]}
      >
        <img
          src="/logo.png"
          alt=""
          draggable={false}
          class="size-24 rounded-3xl shadow-lg shadow-black/25"
        />
        <div class="grid grid-cols-[auto_auto] items-center gap-x-12 gap-y-3 text-[13px]">
          <Hint label="Browse your command history" keys="↑" />
          <Hint label="Autocomplete paths and commands" keys="Tab" />
          <Hint
            label="Switch between Shell and AI"
            keys={shortcutLabel(
              "terminal.toggleInput",
              topic?.value?.shortcuts,
            )}
          />
          <Hint
            label="Open the AI assistant"
            keys={shortcutLabel("ai.toggle", topic?.value?.shortcuts)}
          />
        </div>
      </div>
    </Show>
  );
}

function Hint(props: { label: string; keys: string }) {
  return (
    <>
      <span class="justify-self-start text-muted-foreground/60">
        {props.label}
      </span>
      <span class="flex items-center gap-1 justify-self-end">
        <For each={props.keys.split(" ")}>
          {(key) => (
            <kbd class="inline-flex h-[22px] min-w-[22px] items-center justify-center rounded-md border border-border/45 bg-muted/30 px-1.5 font-sans text-[11px] font-medium text-muted-foreground/80">
              {key}
            </kbd>
          )}
        </For>
      </span>
    </>
  );
}
