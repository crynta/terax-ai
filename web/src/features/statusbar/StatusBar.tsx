import type { WorkspaceEnv } from "@/core/commands";
import { CwdBreadcrumb } from "@/features/statusbar/CwdBreadcrumb";
import { Icon } from "@/ui/Icon";
import { Kbd } from "@/ui/kbd";
import {
  Alert02Icon,
  AlertCircleIcon,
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
        <button
          type="button"
          onClick={() => props.onAsk()}
          aria-expanded={props.asking ? "true" : "false"}
          class={[
            "ml-2 flex h-6 shrink-0 items-center gap-1.5 rounded-md border px-2 text-xs transition-colors hover:border-border hover:bg-accent hover:text-foreground",
            props.asking
              ? "border-border bg-accent text-foreground"
              : "border-border/60 bg-card text-muted-foreground",
          ]}
        >
          <Show when={props.askStatus}>
            {(status) => (
              <Icon
                icon={status().error ? AlertCircleIcon : Loading03Icon}
                size={12}
                strokeWidth={2}
                class={status().error ? "text-destructive" : "animate-spin"}
              />
            )}
          </Show>
          <span>Ask Terax</span>
          <Show when={props.askStatus}>
            {(status) => (
              <span class="max-w-44 truncate text-muted-foreground">
                {status().label}
              </span>
            )}
          </Show>
          <Show when={props.askShortcut}>
            <Kbd class="h-4 min-w-4 px-1">{props.askShortcut}</Kbd>
          </Show>
        </button>
      </div>
    </footer>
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
