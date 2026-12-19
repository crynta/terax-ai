import { commands, type PaneNode, type Tab } from "@/core/commands";
import { PaneContent, type PaneContentRegistry } from "@/features/panes";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import {
  AiContentGenerator02Icon,
  Cancel01Icon,
  CommandLineIcon,
  Folder01Icon,
  GitBranchIcon,
  TerminalIcon,
} from "@hugeicons/core-free-icons";
import { homeRelativePath } from "@/core/homeRelativePath";
import { IS_LINUX, IS_MAC, IS_WINDOWS } from "@/core/platform";
import { dynamic, type JSX } from "@solidjs/web";
import {
  type Component,
  createEffect,
  createSignal,
  onSettled,
  Show,
} from "solid-js";
import { OsIcon } from "./OsIcon";

const OS = IS_MAC
  ? "macOS"
  : IS_WINDOWS
    ? "Windows"
    : IS_LINUX
      ? "Linux"
      : null;
export type InputMode = "shell" | "ai";

function leafCwd(node: PaneNode, leafId: number): string | null | undefined {
  if (node.kind === "leaf") return node.id === leafId ? node.cwd : undefined;
  for (const child of node.children) {
    const cwd = leafCwd(child, leafId);
    if (cwd != null) return cwd;
  }
}

export function activeTerminalCwd(tab: Tab | undefined): string | null {
  return tab?.kind === "terminal"
    ? (leafCwd(tab.tree, tab.activeLeafId) ?? tab.cwd ?? null)
    : null;
}

function Chip(props: {
  label?: string;
  title?: string;
  icon?: typeof Folder01Icon;
  children?: JSX.Element;
}) {
  return (
    <div
      title={props.title}
      class={[
        "group inline-flex h-[22px] items-center gap-1.5 rounded-md border text-[11px] leading-none",
        props.label ? "px-2" : "px-1.5",
        "animate-in fade-in-0 zoom-in-95 duration-150 pointer-events-none select-none border-border/40 bg-foreground/[0.03] text-foreground/75",
      ]}
    >
      {props.children}
      <Show when={props.icon}>
        {(icon) => (
          <Icon
            icon={icon()}
            size={11}
            strokeWidth={1.75}
            class="shrink-0 text-foreground/60"
          />
        )}
      </Show>
      <Show when={props.label}>
        <span class="max-w-[12rem] truncate font-medium">{props.label}</span>
      </Show>
    </div>
  );
}

function ModeToggle(props: {
  mode: InputMode;
  onMode: (value: InputMode) => void;
}) {
  return (
    <div class="relative grid shrink-0 grid-cols-2 rounded-md p-0.5 text-[10.5px] ring-1 ring-inset ring-border/35">
      <span
        aria-hidden="true"
        class="pointer-events-none absolute inset-y-0.5 left-0.5 w-[calc(50%-2px)] rounded-[4px] bg-accent/60 transition-transform duration-200 ease-out"
        style={{
          transform: props.mode === "ai" ? "translateX(100%)" : "translateX(0)",
        }}
      />
      <ModeButton mode="shell" current={props.mode} onMode={props.onMode} />
      <ModeButton mode="ai" current={props.mode} onMode={props.onMode} />
    </div>
  );
}

function ModeButton(props: {
  mode: InputMode;
  current: InputMode;
  onMode: (value: InputMode) => void;
}) {
  return (
    <button
      type="button"
      aria-pressed={props.current === props.mode ? "true" : "false"}
      onClick={() => props.onMode(props.mode)}
      class={[
        "relative z-10 flex items-center justify-center gap-1 rounded-[4px] px-2 py-[2.5px] font-medium transition-colors",
        props.current === props.mode
          ? "text-foreground/90"
          : "text-muted-foreground/70 hover:text-foreground",
      ]}
    >
      <Icon
        icon={props.mode === "ai" ? AiContentGenerator02Icon : TerminalIcon}
        size={11}
        strokeWidth={1.75}
      />
      {props.mode === "ai" ? "AI" : "Shell"}
    </button>
  );
}

export function WorkspaceInputBar(props: {
  native: boolean;
  prompt?: Component<{ leafId: number; focused: boolean; shortcut: string }>;
  leafId?: number;
  /** Shell program of the active terminal, when the host can resolve it. */
  shellName?: (leafId: number) => Promise<string | null>;
  shortcut?: string;
  attachment?: string;
  consumeAttachment?(): void;
  block: boolean;
  terminal: boolean;
  cwd: string | null;
  home: string | null;
  branch?: string | null;
  assistantVisible: boolean;
  providerConfigured?: boolean;
  providersLoading?: boolean;
  onConnect?(): void;
  conversationVisible?: boolean;
  onMode: (value: InputMode) => void;
  registry?: PaneContentRegistry;
}) {
  const open = () => props.block || props.assistantVisible;
  const assistant = () =>
    props.assistantVisible && props.providerConfigured !== false;
  const mode = () => (assistant() ? "ai" : "shell");
  const shellPrompt = () =>
    props.block && props.prompt && props.leafId !== undefined
      ? { Shell: props.prompt, leaf: props.leafId }
      : undefined;
  const [shell, setShell] = createSignal<string>();
  const [mounted, setMounted] = createSignal(false);
  const [chatLoaded, setChatLoaded] = createSignal(false);
  let composer: HTMLDivElement | undefined;
  let shellRequested = false;
  let disposed = false;
  onSettled(() => () => {
    disposed = true;
  });
  createEffect(
    () => ({
      open: open(),
      terminal: props.terminal,
      assistant:
        props.providerConfigured !== false &&
        (props.assistantVisible || !!props.conversationVisible),
    }),
    ({ open, terminal, assistant }) => {
      if (open || assistant) setMounted(true);
      if (assistant) setChatLoaded(true);
      if (open && terminal && props.native && !shellRequested) {
        shellRequested = true;
        const lookup = props.shellName;
        const request =
          lookup && props.leafId !== undefined
            ? lookup(props.leafId)
            : commands.ptyShellName();
        void request
          .then((value) => {
            if (!disposed) setShell(value || undefined);
          })
          .catch(() => {});
      }
    },
  );

  createEffect(
    () => assistant() && chatLoaded(),
    (visible) => {
      if (!visible) return;
      const frame = requestAnimationFrame(() => {
        composer
          ?.querySelector<HTMLElement>(
            "[autofocus], textarea, input:not([type=hidden])",
          )
          ?.focus({ preventScroll: true });
      });
      return () => cancelAnimationFrame(frame);
    },
  );

  return (
    <Show when={open() || props.conversationVisible || mounted()}>
      <div
        data-ai-input-bar=""
        data-state={open() ? "open" : "closed"}
        class="terax-reveal"
        aria-hidden={open() ? "false" : "true"}
        inert={!open()}
      >
        <div>
          <Show
            when={
              props.providerConfigured === false &&
              !props.block &&
              !props.providersLoading
            }
          >
            <fieldset
              aria-label="AI provider setup"
              class="flex min-h-10 min-w-0 flex-wrap items-center gap-x-3 gap-y-2 border-t border-border/60 px-3 py-2 text-xs"
              onKeyDown={(event) => {
                if (
                  event.key !== "Escape" ||
                  event.isComposing ||
                  event.keyCode === 229 ||
                  event.defaultPrevented
                )
                  return;
                event.preventDefault();
                event.stopPropagation();
                props.onMode("shell");
              }}
            >
              <span class="min-w-0 flex-1 basis-36 text-muted-foreground">
                Connect an AI provider or configure a local model.
              </span>
              <div class="flex shrink-0 items-center gap-1">
                <Button size="xs" onClick={props.onConnect}>
                  Connect provider
                </Button>
                <Button
                  type="button"
                  size="icon-xs"
                  variant="ghost"
                  aria-label="Close AI panel"
                  title="Close AI panel (Esc)"
                  onClick={() => props.onMode("shell")}
                >
                  <Icon icon={Cancel01Icon} size={12} />
                </Button>
              </div>
            </fieldset>
          </Show>
          <div
            hidden={props.providerConfigured === false && !props.block}
            class="shrink-0 border-t border-border/60 bg-foreground/[0.02] px-3 py-2"
          >
            <div class="flex flex-col gap-2 rounded-lg px-1 py-1">
              <Show when={props.terminal}>
                <div class="flex flex-wrap items-center gap-1.5">
                  {OS && (
                    <Chip title={OS}>
                      <OsIcon os={OS} />
                    </Chip>
                  )}
                  <Show when={props.cwd}>
                    {(cwd) => (
                      <Chip
                        title={cwd()}
                        label={homeRelativePath(cwd(), props.home)}
                        icon={Folder01Icon}
                      />
                    )}
                  </Show>
                  <Show when={props.branch}>
                    {(branch) => (
                      <Chip
                        title={`Branch: ${branch()}`}
                        label={branch()}
                        icon={GitBranchIcon}
                      />
                    )}
                  </Show>
                  <Show when={shell()}>
                    {(name) => <Chip label={name()} icon={CommandLineIcon} />}
                  </Show>
                </div>
              </Show>
              <div class="flex items-end gap-2.5">
                <div class="relative min-w-0 flex-1">
                  <Show when={shellPrompt()}>
                    {(prompt) => {
                      const Shell = dynamic(() => prompt().Shell);
                      return (
                        <div hidden={assistant()} inert={assistant()}>
                          <Shell
                            leafId={prompt().leaf}
                            focused={!assistant()}
                            shortcut={props.shortcut ?? ""}
                          />
                        </div>
                      );
                    }}
                  </Show>
                  <Show
                    when={
                      chatLoaded() ||
                      (props.providerConfigured !== false &&
                        (props.assistantVisible || props.conversationVisible))
                    }
                  >
                    <div
                      ref={composer}
                      hidden={!assistant()}
                      inert={!assistant()}
                    >
                      <PaneContent
                        content={{
                          kind: "chat",
                          get attachment() {
                            return props.attachment;
                          },
                          consumeAttachment: props.consumeAttachment,
                          get visible() {
                            return (
                              props.assistantVisible ||
                              !!props.conversationVisible
                            );
                          },
                        }}
                        registry={props.registry}
                      />
                    </div>
                  </Show>
                </div>
                <Show
                  when={
                    props.providerConfigured !== false &&
                    props.block &&
                    (props.prompt || props.registry?.chat)
                  }
                >
                  <div class="shrink-0 pb-px">
                    <ModeToggle mode={mode()} onMode={props.onMode} />
                  </div>
                </Show>
              </div>
            </div>
          </div>
        </div>
      </div>
    </Show>
  );
}
