import { EmptyState } from "@/ui/EmptyState";
import { Icon } from "@/ui/Icon";
import {
  Cancel01Icon,
  Globe02Icon,
  InformationCircleIcon,
  LinkSquare02Icon,
} from "@hugeicons/core-free-icons";
import { loopbackPreviewOrigin } from "@/features/preview/lib/previewUrl";
import {
  createEffect,
  createMemo,
  createSignal,
  Match,
  Show,
  Switch,
  untrack,
} from "solid-js";
import { openInBrowser, PreviewAddressBar } from "./PreviewAddressBar";
import { isAllowedPreviewUrl } from "./previewUrl";

export function PreviewPane(props: {
  url: string;
  visible: boolean;
  focused?: boolean;
  onUrlChange(url: string): void;
}) {
  const [nonce, setNonce] = createSignal(0);
  const foreground = createMemo(() => props.visible && props.focused !== false);
  const [loaded, setLoaded] = createSignal(untrack(() => props.visible));
  const [dismissedOrigin, setDismissedOrigin] = createSignal<string>();
  const allowed = createMemo(() => isAllowedPreviewUrl(props.url));
  const origin = createMemo(() =>
    allowed() ? new URL(props.url).origin : undefined,
  );
  const notice = () =>
    origin() &&
    (loopbackPreviewOrigin(props.url)
      ? "Signing in may not work here."
      : "Some sites stay blank here.");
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
        visible={foreground()}
        url={props.url}
        onSubmit={props.onUrlChange}
        onReload={reload}
      />
      <Show when={notice() && origin() !== dismissedOrigin()}>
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
          <span class="min-w-0 flex-1 truncate" title={notice()}>
            {notice()}
          </span>
          <button
            type="button"
            onClick={() => openInBrowser(props.url)}
            class="flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 font-medium outline-none hover:bg-sky-500/15 focus-visible:ring-2 focus-visible:ring-ring/50"
          >
            <Icon icon={LinkSquare02Icon} size={10} strokeWidth={1.75} />
            Open in browser
          </button>
          <button
            type="button"
            aria-label="Dismiss"
            title="Dismiss"
            onClick={() => setDismissedOrigin(origin())}
            class="flex size-5 shrink-0 items-center justify-center rounded outline-none hover:bg-sky-500/15 focus-visible:ring-2 focus-visible:ring-ring/50"
          >
            <Icon icon={Cancel01Icon} size={10} strokeWidth={2} />
          </button>
        </div>
      </Show>
      <div
        class={
          frame()
            ? "relative min-h-0 flex-1 bg-white"
            : "relative min-h-0 flex-1 bg-background"
        }
      >
        <Switch
          fallback={
            <EmptyState
              icon={Globe02Icon}
              title="Nothing to preview yet"
              text="Type an address, or pick the port your project runs on."
            />
          }
        >
          <Match when={props.url && !allowed()}>
            <p class="p-4 text-sm text-destructive">
              This address cannot be shown in a preview.
            </p>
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
