import type { WorkspaceEnv } from "@/core/commands";
import { CwdBreadcrumb } from "@/features/statusbar/CwdBreadcrumb";
import { WorkspaceEnvSelector } from "@/features/statusbar/WorkspaceEnvSelector";
import { Icon } from "@/ui/Icon";
import { Kbd } from "@/ui/kbd";
import {
  Alert02Icon,
  CancelCircleIcon,
  IncognitoIcon,
} from "@hugeicons/core-free-icons";
import { IS_WINDOWS } from "@shared/lib/platform";
import { type Element, Show } from "solid-js";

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
  agentControls?: Element;
  composerControls?: Element;
  onOpenAi: () => void;
  aiShortcut?: string;
}) {
  return (
    <footer class="flex h-8 shrink-0 items-center justify-between gap-3 pl-3 pr-4 text-[11px]">
      <div class="flex min-w-0 flex-1 items-center gap-2">
        {IS_WINDOWS && (
          <Show when={props.onWorkspaceChange}>
            {(onSelect) => (
              <WorkspaceEnvSelector
                environment={props.environment}
                onSelect={(env) => onSelect()(env)}
              />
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
        {props.lspStatus}
        <Show when={props.diagnostics}>
          {(counts) => <DiagnosticsBadge counts={counts()} />}
        </Show>
        <Show when={props.privateActive}>
          <span
            title="AI can't see this terminal's output. Use it for secrets, SSH, or anything you don't want sent to the model."
            class="flex shrink-0 cursor-default items-center gap-1 rounded-full bg-amber-500/15 px-2 py-0.5 text-[10.5px] font-medium text-amber-700 dark:text-amber-400"
          >
            <Icon icon={IncognitoIcon} size={11} strokeWidth={2} />
            <span>Private: hidden from AI</span>
          </span>
        </Show>
      </div>
      <div class="flex shrink-0 items-center gap-1.5">
        {props.agentControls}
        {props.composerControls ?? (
          <button
            type="button"
            onClick={() => props.onOpenAi()}
            class="flex h-6 items-center gap-1.5 rounded-md border border-border/60 bg-card px-2 text-xs text-muted-foreground transition-colors hover:border-border hover:bg-accent hover:text-foreground animate-in slide-in-from-top-2 duration-200 ease-out"
            title="Open AI agent"
          >
            <span>Open AI agent</span>
            <Show when={props.aiShortcut}>
              <Kbd class="h-4 min-w-4 px-1">{props.aiShortcut}</Kbd>
            </Show>
          </button>
        )}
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
