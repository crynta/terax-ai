import type {
  GitCommitFileChange_Serialize,
  GitLogEntry,
  RemoteWebInfo,
} from "@/core/commands";
import { Button } from "@/ui/button";
import { FileIcon } from "@/ui/FileIcon";
import { Icon } from "@/ui/Icon";
import { Spinner } from "@/ui/spinner";
import { Copy01Icon, LinkSquare02Icon } from "@hugeicons/core-free-icons";
import { cn } from "@shared/lib/utils";
import { Portal } from "@solidjs/web";
import { openUrl } from "@tauri-apps/plugin-opener";
import { createSignal, For, Match, onSettled, Show, Switch } from "solid-js";
import { absoluteTime, basename, dirname, statusTone } from "./presentation";

type FileChange = GitCommitFileChange_Serialize;
export type CommitFilesState =
  | { state: "loading" }
  | { state: "loaded"; files: FileChange[] }
  | { state: "error"; message: string };

const remoteLinks = {
  github: { label: "View on GitHub", path: "/commit/" },
  gitlab: { label: "View on GitLab", path: "/-/commit/" },
  bitbucket: { label: "View on Bitbucket", path: "/commits/" },
};

export function CommitDetail(props: {
  commit: GitLogEntry;
  trigger: HTMLButtonElement;
  x: number;
  y: number;
  files: CommitFilesState | undefined;
  remote: RemoteWebInfo | null;
  onClose: () => void;
  onRetry: () => void;
  onOpenFile: (file: FileChange) => void;
}) {
  let panel!: HTMLDivElement;
  let copyTimer: number | undefined;
  let disposed = false;
  const [copied, setCopied] = createSignal(false);
  const [actionError, setActionError] = createSignal<string>();
  const files = () => {
    const entry = props.files;
    return entry?.state === "loaded" ? entry.files : [];
  };
  const fileError = () =>
    props.files?.state === "error" ? props.files.message : undefined;

  onSettled(() => {
    const place = () => {
      const padding = 16;
      const below = window.innerHeight - props.y - padding - 4;
      const above = props.y - padding - 4;
      panel.style.maxHeight = "";
      const upward = panel.offsetHeight > below && above > below;
      panel.style.maxHeight = `min(60vh, ${Math.max(0, upward ? above : below)}px)`;
      panel.style.left = `${Math.max(padding, Math.min(props.x, window.innerWidth - panel.offsetWidth - padding))}px`;
      panel.style.top = upward ? "auto" : `${props.y + 4}px`;
      panel.style.bottom = upward
        ? `${window.innerHeight - props.y + 4}px`
        : "auto";
    };
    const dismiss = (event: PointerEvent | FocusEvent) => {
      if (
        event.target instanceof Node &&
        !panel.contains(event.target) &&
        !props.trigger.contains(event.target)
      )
        props.onClose();
    };
    const onEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      event.preventDefault();
      event.stopPropagation();
      props.trigger.focus();
      props.onClose();
    };
    place();
    panel.focus({ preventScroll: true });
    const observer = new ResizeObserver(place);
    observer.observe(panel);
    window.addEventListener("resize", place);
    document.addEventListener("pointerdown", dismiss);
    document.addEventListener("focusin", dismiss);
    document.addEventListener("keydown", onEscape, true);
    return () => {
      disposed = true;
      window.clearTimeout(copyTimer);
      observer.disconnect();
      window.removeEventListener("resize", place);
      document.removeEventListener("pointerdown", dismiss);
      document.removeEventListener("focusin", dismiss);
      document.removeEventListener("keydown", onEscape, true);
    };
  });

  async function copySha() {
    setActionError(undefined);
    try {
      await navigator.clipboard.writeText(props.commit.sha);
      if (disposed) return;
      setCopied(true);
      window.clearTimeout(copyTimer);
      copyTimer = window.setTimeout(() => setCopied(false), 1100);
    } catch {
      if (!disposed) setActionError("Could not copy SHA");
    }
  }

  return (
    <Portal>
      <div
        ref={panel}
        role="dialog"
        aria-label="Commit details"
        tabindex={-1}
        class="fixed z-50 flex max-h-[60vh] w-[420px] max-w-[calc(100vw-2rem)] flex-col overflow-hidden rounded-xl border bg-popover text-popover-foreground shadow-xl outline-none"
      >
        <div class="shrink-0 border-b border-border/45 p-3">
          <div class="flex items-start gap-2">
            <span class="mt-px shrink-0 rounded bg-muted/65 px-1.5 py-0.5 font-mono text-[10.5px] leading-none tabular-nums text-muted-foreground">
              {props.commit.shortSha}
            </span>
            <div class="min-w-0 flex-1 text-[12.5px] font-semibold leading-snug text-foreground">
              {props.commit.subject || (
                <span class="text-muted-foreground">(no subject)</span>
              )}
            </div>
          </div>
          <div class="mt-2 flex min-w-0 items-center gap-1.5 text-[10.5px] text-muted-foreground">
            <span class="truncate">{props.commit.author || "Unknown"}</span>
            <Show when={props.commit.authorEmail}>
              <span class="text-muted-foreground/45">·</span>
              <span class="truncate text-muted-foreground/85">
                {props.commit.authorEmail}
              </span>
            </Show>
            <span class="text-muted-foreground/45">·</span>
            <span class="shrink-0 tabular-nums">
              {absoluteTime(props.commit.timestampSecs)}
            </span>
          </div>
          <div class="mt-2.5 flex items-center gap-1">
            <Button
              size="xs"
              variant="ghost"
              class="h-6 cursor-pointer gap-1.5 px-1.5 text-[11px] text-muted-foreground hover:text-foreground"
              onClick={() => void copySha()}
            >
              <Icon icon={Copy01Icon} size={11} strokeWidth={1.9} />
              {copied() ? "Copied" : "Copy SHA"}
            </Button>
            <Show when={props.remote}>
              {(remote) => (
                <Button
                  size="xs"
                  variant="ghost"
                  class="h-6 cursor-pointer gap-1.5 px-1.5 text-[11px] text-muted-foreground hover:text-foreground"
                  onClick={() => {
                    const { baseUrl, host } = remote();
                    setActionError(undefined);
                    void openUrl(
                      `${baseUrl}${remoteLinks[host].path}${props.commit.sha}`,
                    ).catch(() => {
                      if (!disposed)
                        setActionError("Could not open commit on the remote");
                    });
                  }}
                >
                  <Icon icon={LinkSquare02Icon} size={11} strokeWidth={1.9} />
                  {remoteLinks[remote().host].label}
                </Button>
              )}
            </Show>
          </div>
          <Show when={actionError()}>
            <div role="status" class="mt-1 text-[11px] text-destructive">
              {actionError()}
            </div>
          </Show>
        </div>
        <Switch>
          <Match when={!props.files || props.files.state === "loading"}>
            <div class="flex items-center gap-2 px-3 py-3 text-[11px] text-muted-foreground">
              <Spinner class="size-3" />
              Loading files…
            </div>
          </Match>
          <Match when={fileError()}>
            <div class="flex items-center justify-between gap-2 px-3 py-3 text-[11px] text-destructive">
              <span class="truncate">{fileError()}</span>
              <Button size="xs" variant="ghost" onClick={() => props.onRetry()}>
                Retry
              </Button>
            </div>
          </Match>
          <Match when={files().length === 0}>
            <div class="px-3 py-3 text-[11px] text-muted-foreground">
              No file changes.
            </div>
          </Match>
          <Match when={files().length > 0}>
            <div class="flex shrink-0 items-center justify-between px-3 pb-1 pt-2 text-[10px] font-semibold uppercase tracking-[0.16em] text-muted-foreground/85">
              <span>Files</span>
              <span class="rounded-sm bg-muted/55 px-1 py-px text-[9.5px] tabular-nums text-muted-foreground/85 normal-case tracking-normal">
                {files().length}
              </span>
            </div>
            <div class="min-h-0 flex-1 overflow-y-auto overflow-x-hidden [scrollbar-gutter:stable]">
              <ul class="space-y-px px-1.5 pb-2">
                <For each={files()}>
                  {(file) => (
                    <li>
                      <FileRow
                        file={file}
                        onOpen={() => props.onOpenFile(file)}
                      />
                    </li>
                  )}
                </For>
              </ul>
            </div>
          </Match>
        </Switch>
      </div>
    </Portal>
  );
}

function FileRow(props: { file: FileChange; onOpen: () => void }) {
  const fileName = () => basename(props.file.path);
  const dir = () => dirname(props.file.path);
  return (
    <button
      type="button"
      onClick={() => props.onOpen()}
      class="group flex h-7 w-full cursor-pointer items-center gap-2 rounded-md px-1.5 text-left transition-colors hover:bg-accent/40"
    >
      <FileIcon name={fileName()} class="size-3.5 shrink-0" />
      <div class="flex min-w-0 flex-1 items-baseline gap-1.5 leading-none">
        <span class="truncate text-[11.5px] font-medium leading-tight">
          {fileName()}
        </span>
        {dir() ? (
          <span class="min-w-0 flex-1 truncate text-[10px] leading-tight text-muted-foreground/80">
            {dir()}
          </span>
        ) : null}
      </div>
      <div class="flex shrink-0 items-center gap-1 text-[10px] tabular-nums">
        {props.file.isBinary ? (
          <span class="text-muted-foreground/70">binary</span>
        ) : (
          <>
            {props.file.added > 0 ? (
              <span class="text-emerald-600 dark:text-emerald-400">
                +{props.file.added}
              </span>
            ) : null}
            {props.file.removed > 0 ? (
              <span class="text-rose-600 dark:text-rose-400">
                −{props.file.removed}
              </span>
            ) : null}
          </>
        )}
      </div>
      <span
        class={cn(
          "inline-flex w-4 shrink-0 justify-center text-[9.5px] font-bold leading-none tabular-nums",
          statusTone(props.file.status),
        )}
        title={props.file.statusLabel}
      >
        {props.file.status.toUpperCase()}
      </span>
    </button>
  );
}
