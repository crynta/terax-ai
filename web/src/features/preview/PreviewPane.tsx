import { Icon } from "@/ui/Icon";
import {
  Alert02Icon,
  Cancel01Icon,
  Globe02Icon,
  InformationCircleIcon,
  LinkSquare02Icon,
} from "@hugeicons/core-free-icons";
import { loopbackPreviewOrigin } from "@shared/modules/preview/lib/previewUrl";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  createEffect,
  createMemo,
  createSignal,
  Match,
  Show,
  Switch,
  untrack,
} from "solid-js";
import { PreviewAddressBar } from "./PreviewAddressBar";
import { isAllowedPreviewUrl } from "./previewUrl";

export function PreviewPane(props: {
  url: string;
  visible: boolean;
  onUrlChange(url: string): void;
}) {
  const [nonce, setNonce] = createSignal(0);
  const [loaded, setLoaded] = createSignal(untrack(() => props.visible));
  const [dismissedCookieOrigin, setDismissedCookieOrigin] = createSignal<
    string | null
  >(null);
  const allowed = createMemo(() => isAllowedPreviewUrl(props.url));
  const cookieOrigin = createMemo(() =>
    allowed() ? loopbackPreviewOrigin(props.url) : null,
  );
  const frame = createMemo(() => {
    const url = props.url;
    return url && allowed() && loaded() ? { url, revision: nonce() } : null;
  });
  const reload = () => {
    setLoaded(true);
    setNonce((n) => n + 1);
  };
  createEffect(
    () => props.visible,
    (visible) => {
      if (visible) {
        setLoaded(true);
        return;
      }
      const timer = window.setTimeout(() => setLoaded(false), 30_000);
      return () => clearTimeout(timer);
    },
  );

  return (
    <div
      class="flex h-full w-full flex-col overflow-hidden bg-background"
      style={{
        visibility: props.visible ? "visible" : "hidden",
        "pointer-events": props.visible ? "auto" : "none",
      }}
    >
      <PreviewAddressBar
        visible={props.visible}
        url={props.url}
        onSubmit={props.onUrlChange}
        onReload={reload}
      />
      <Show when={props.url && !cookieOrigin()}>
        <div class="flex h-7 shrink-0 items-center gap-1.5 border-b border-border/60 bg-amber-500/8 px-3 text-[11px] text-amber-600 dark:text-amber-400">
          <Icon
            icon={Alert02Icon}
            size={12}
            strokeWidth={1.75}
            class="shrink-0"
          />
          <span class="truncate">
            Many public sites refuse to embed (X-Frame-Options). If the page is
            blank, open it externally.
          </span>
        </div>
      </Show>
      <Show when={cookieOrigin() && cookieOrigin() !== dismissedCookieOrigin()}>
        <div
          role="note"
          class="flex h-7 shrink-0 items-center gap-1.5 border-b border-border/60 bg-sky-500/8 px-3 text-[11px] text-sky-700 dark:text-sky-300"
        >
          <Icon
            icon={InformationCircleIcon}
            size={12}
            strokeWidth={1.75}
            class="shrink-0"
          />
          <span
            class="min-w-0 flex-1 truncate"
            title="Cookie-based sign-in may not work in the sandboxed preview."
          >
            Cookie-based sign-in may not work in preview.
          </span>
          <button
            type="button"
            onClick={() => void openUrl(props.url).catch(console.error)}
            class="flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 font-medium hover:bg-sky-500/15"
          >
            <Icon icon={LinkSquare02Icon} size={10} strokeWidth={1.75} />
            Open in browser
          </button>
          <button
            type="button"
            aria-label="Dismiss cookie sign-in notice"
            title="Dismiss"
            onClick={() => setDismissedCookieOrigin(cookieOrigin())}
            class="flex size-5 shrink-0 items-center justify-center rounded text-sky-700/70 hover:bg-sky-500/15 hover:text-sky-800 dark:text-sky-300/70 dark:hover:text-sky-200"
          >
            <Icon icon={Cancel01Icon} size={10} strokeWidth={2} />
          </button>
        </div>
      </Show>
      <div
        class={
          props.url
            ? "relative min-h-0 flex-1 bg-white"
            : "relative min-h-0 flex-1 bg-background"
        }
      >
        <Switch fallback={<EmptyState />}>
          <Match when={props.url && !allowed()}>
            <p class="p-4 text-sm text-destructive">
              This URL cannot be loaded in preview.
            </p>
          </Match>
          <Match when={props.url && !loaded()}>
            <SuspendedState onReload={reload} />
          </Match>
          <Match when={frame()} keyed>
            {(entry) => (
              <iframe
                src={entry.url}
                title="Preview"
                class="h-full w-full border-0"
                sandbox="allow-scripts allow-same-origin allow-forms allow-popups allow-popups-to-escape-sandbox allow-downloads"
                referrerpolicy="no-referrer"
                allow="clipboard-read; clipboard-write; fullscreen"
              />
            )}
          </Match>
        </Switch>
      </div>
    </div>
  );
}

function SuspendedState({ onReload }: { onReload: () => void }) {
  return (
    <div class="flex h-full w-full flex-col items-center justify-center gap-3 px-6 text-center">
      <div class="flex size-10 items-center justify-center rounded-2xl border border-border/60 bg-card text-muted-foreground">
        <Icon icon={Globe02Icon} size={18} strokeWidth={1.5} />
      </div>
      <div class="space-y-1">
        <p class="text-[12.5px] font-medium text-foreground">
          Preview suspended
        </p>
        <p class="max-w-xs text-[11px] leading-relaxed text-muted-foreground">
          Released to free memory after sitting in the background.
        </p>
      </div>
      <button
        type="button"
        onClick={onReload}
        class="rounded-md border border-border/60 bg-card px-3 py-1 text-[11px] hover:bg-accent/50"
      >
        Reload
      </button>
    </div>
  );
}

function EmptyState() {
  return (
    <div class="flex h-full w-full flex-col items-center justify-center gap-4 px-6 text-center">
      <div class="flex size-12 items-center justify-center rounded-2xl border border-border/60 bg-card text-muted-foreground">
        <Icon icon={Globe02Icon} size={20} strokeWidth={1.5} />
      </div>
      <div class="space-y-1.5">
        <p class="text-sm font-medium text-foreground">
          Nothing to preview yet
        </p>
        <p class="max-w-sm text-xs leading-relaxed text-muted-foreground">
          Type a URL above, or open the{" "}
          <span class="rounded bg-muted px-1 py-0.5 font-mono text-[10.5px]">
            Ports
          </span>{" "}
          dropdown to jump straight to your running dev server. Public sites
          often block embedding. Open them in your browser via the link icon if
          you see a blank page.
        </p>
      </div>
    </div>
  );
}
