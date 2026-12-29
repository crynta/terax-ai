import type { WorkspaceEnv } from "@/core/commands";
import { CwdBreadcrumb } from "@/features/statusbar/CwdBreadcrumb";
import { Icon } from "@/ui/Icon";
import {
  Alert02Icon,
  AlertCircleIcon,
  ArrowDown01Icon,
  CancelCircleIcon,
  Loading03Icon,
} from "@hugeicons/core-free-icons";
import { IS_WINDOWS } from "@/core/platform";
import { ReviewButton, type ReviewButtonProps } from "./ReviewButton";
import { type Element, lazy, Loading, Show } from "solid-js";

const PrivateBadge = lazy(() => import("./PrivateBadge"));
const WorkspaceEnvSelector = lazy(() => import("./WorkspaceEnvSelector"), {
  export: "WorkspaceEnvSelector",
});

type Diagnostics = { errors: number; warnings: number };

export function StatusBar(props: {
  cwd: string | null;
  filePath?: string | null;
  home: string | null;
  onCd: (path: string) => void;
  showHidden?: boolean;
  environment?: WorkspaceEnv | null;
  onWorkspaceChange?: (env: WorkspaceEnv) => void;
  privateActive: boolean;
  diagnostics?: Diagnostics;
  lspStatus?: Element;
  tabMenu?: Element;
  /** Model, context and limits of the session on screen. */
  usage?: Element;
  voice?: Element;
  review?: ReviewButtonProps;
  onAsk: () => void;
  /** The chat is open. */
  asking?: boolean;
  /** What it does right now, which also shows while it is closed. */
  askStatus?: { label: string; error?: boolean };
  askShortcut?: string;
}) {
  return (
    <footer class="flex h-8 shrink-0 items-center justify-between gap-3 pl-3 pr-4 text-[11px]">
      <div class="flex min-w-0 flex-1 items-center gap-2">
        {IS_WINDOWS && (
          <Show when={props.onWorkspaceChange}>
            {(onSelect) => (
              <Loading>
                <WorkspaceEnvSelector
                  environment={props.environment}
                  onSelect={(env) => onSelect()(env)}
                />
              </Loading>
            )}
          </Show>
        )}
        <CwdBreadcrumb
          cwd={props.cwd}
          filePath={props.filePath}
          home={props.home}
          showHidden={props.showHidden}
          environment={props.environment}
          onCd={props.onCd}
        />
        {props.tabMenu}
        {props.lspStatus}
        <Show when={props.diagnostics}>
          {(counts) => <DiagnosticsBadge counts={counts()} />}
        </Show>
        <Show when={props.privateActive}>
          <Loading>
            <PrivateBadge />
          </Loading>
        </Show>
      </div>
      {/* The gaps come from the padding of the buttons themselves. */}
      <div class="flex shrink-0 items-center gap-0.5">
        {props.usage}
        {props.voice}
        <Show when={props.review}>
          {(review) => <ReviewButton {...review()} />}
        </Show>
        <AskButton
          open={props.asking}
          status={props.askStatus}
          shortcut={props.askShortcut}
          onAsk={props.onAsk}
        />
      </div>
    </footer>
  );
}

/**
 * Opens the chat, and while it is open the same place puts it away. Both faces
 * lie on each other, so the button keeps its width and nothing moves.
 */
function AskButton(props: {
  open?: boolean;
  status?: { label: string; error?: boolean };
  shortcut?: string;
  onAsk: () => void;
}) {
  const label = () => (props.open ? "Close Ask Terax" : "Ask Terax");
  return (
    <button
      type="button"
      onClick={() => props.onAsk()}
      aria-expanded={props.open ? "true" : "false"}
      aria-label={
        !props.open && props.status
          ? `Ask Terax, ${props.status.label}`
          : label()
      }
      title={props.shortcut ? `${label()} (${props.shortcut})` : label()}
      class={[
        "ml-2 grid h-6 shrink-0 items-center rounded-md border px-2 text-xs outline-none transition-colors *:col-start-1 *:row-start-1 hover:border-border hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50",
        props.open
          ? "border-border bg-accent text-foreground"
          : "border-border/60 bg-card text-muted-foreground",
      ]}
    >
      <span
        class={[
          "flex items-center gap-1.5 transition-opacity duration-150",
          props.open && "opacity-0",
        ]}
      >
        <Show
          when={props.status}
          fallback={
            <img src="/logo.png" alt="" class="size-4" draggable={false} />
          }
        >
          {(status) => (
            <Icon
              icon={status().error ? AlertCircleIcon : Loading03Icon}
              size={14}
              strokeWidth={2}
              class={[
                "mx-px",
                status().error ? "text-destructive" : "animate-spin",
              ]}
            />
          )}
        </Show>
        <span>Ask Terax</span>
        <Show when={!props.open && props.status}>
          {(status) => (
            <span class="max-w-44 truncate text-muted-foreground">
              {status().label}
            </span>
          )}
        </Show>
      </span>
      <Icon
        icon={ArrowDown01Icon}
        size={14}
        strokeWidth={2}
        class={[
          "justify-self-center transition-[opacity,transform] duration-150",
          !props.open && "-translate-y-1 opacity-0",
        ]}
      />
    </button>
  );
}

function DiagnosticsBadge(props: { counts: Diagnostics }) {
  return (
    <Show when={props.counts.errors || props.counts.warnings}>
      <span class="terax-pill-in flex shrink-0 cursor-default items-center gap-2 text-[10.5px] font-medium tabular-nums">
        <Show when={props.counts.errors > 0}>
          <span class="flex items-center gap-0.5 text-destructive">
            <Icon icon={CancelCircleIcon} size={11} strokeWidth={2} />
            {props.counts.errors}
            <span class="sr-only"> errors</span>
          </span>
        </Show>
        <Show when={props.counts.warnings > 0}>
          <span class="flex items-center gap-0.5 text-amber-700 dark:text-amber-400">
            <Icon icon={Alert02Icon} size={11} strokeWidth={2} />
            {props.counts.warnings}
            <span class="sr-only"> warnings</span>
          </span>
        </Show>
      </span>
    </Show>
  );
}
