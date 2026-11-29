import { commands, type WorkspaceEnv } from "@/core/commands";
import {
  bindMediaPlayback,
  type MediaPreviewKind,
} from "@shared/modules/editor/lib/mediaPreview";
import { convertFileSrc } from "@tauri-apps/api/core";
import {
  createEffect,
  createSignal,
  Match,
  onSettled,
  Show,
  Switch,
} from "solid-js";

function Playback(props: {
  kind: "audio" | "video";
  src: string;
  active: boolean;
}) {
  const [windowActive, setWindowActive] = createSignal(true);
  let media!: HTMLMediaElement;
  onSettled(() => {
    const root = document.documentElement;
    const sync = () =>
      setWindowActive(
        !root.hasAttribute("data-window-inactive") &&
          document.visibilityState === "visible" &&
          document.hasFocus(),
      );
    const observer = new MutationObserver(sync);
    observer.observe(root, {
      attributes: true,
      attributeFilter: ["data-window-inactive"],
    });
    document.addEventListener("visibilitychange", sync);
    window.addEventListener("focus", sync);
    window.addEventListener("blur", sync);
    sync();
    return () => {
      observer.disconnect();
      document.removeEventListener("visibilitychange", sync);
      window.removeEventListener("focus", sync);
      window.removeEventListener("blur", sync);
    };
  });
  const active = () => props.active && windowActive();
  createEffect(active, (next) => bindMediaPlayback(media, next));
  return (
    <Show
      when={props.kind === "video"}
      fallback={
        // biome-ignore lint/a11y/useMediaCaption: Local file previews cannot assume a caption track.
        <audio
          ref={(element) => {
            media = element;
          }}
          controls
          preload="metadata"
          class="w-full max-w-md"
          hidden={!active()}
          src={props.src}
        />
      }
    >
      {/* biome-ignore lint/a11y/useMediaCaption: Local file previews cannot assume captions. */}
      <video
        ref={(element) => {
          media = element;
        }}
        controls
        preload="metadata"
        class="max-w-full max-h-full"
        hidden={!active()}
        src={props.src}
      />
    </Show>
  );
}

export function FileMedia(props: {
  kind: MediaPreviewKind;
  path: string;
  workspace: WorkspaceEnv | null;
  active: boolean;
}) {
  const [attempt, retry] = createSignal(0);
  const [asset, setAsset] = createSignal<{ url?: string; error?: string }>({});
  createEffect(
    () => ({
      path: props.path,
      workspace: props.workspace,
      attempt: attempt(),
    }),
    ({ path, workspace }) => {
      let disposed = false;
      let token: string | undefined;
      setAsset({});
      const revoke = (value: string) =>
        void commands.assetRevoke(value).catch(() => {});
      void commands.assetGrant(path, workspace).then(
        (result) => {
          if (disposed) revoke(result);
          else {
            token = result;
            setAsset({
              url: `${convertFileSrc(path)}?token=${encodeURIComponent(result)}`,
            });
          }
        },
        (error) => {
          if (!disposed) setAsset({ error: String(error) });
        },
      );
      return () => {
        disposed = true;
        if (token) revoke(token);
      };
    },
  );
  const name = () => props.path.split(/[\\/]/).pop();
  return (
    <Show
      when={asset().url}
      fallback={
        <div class="p-4 text-xs text-muted-foreground">
          <Show when={asset().error} fallback="Loading media preview…">
            {(error) => (
              <>
                <p role="alert">Media preview unavailable: {error()}</p>
                <button
                  type="button"
                  class="mt-2 underline"
                  onClick={() => retry((value) => value + 1)}
                >
                  Retry
                </button>
              </>
            )}
          </Show>
        </div>
      }
    >
      {(src) => (
        <div class="flex h-full min-h-0 flex-col items-center justify-center bg-background p-4 overflow-auto">
          <Switch>
            <Match when={props.kind === "image"}>
              <img
                src={src()}
                loading="lazy"
                decoding="async"
                class="max-w-full max-h-full object-contain rounded-md border border-border shadow-sm"
                style={{
                  "background-image":
                    "conic-gradient(var(--muted) 0.25turn, transparent 0.25turn 0.5turn, var(--muted) 0.5turn 0.75turn, transparent 0.75turn)",
                }}
                alt={name()}
              />
            </Match>
            <Match when={props.kind === "pdf"}>
              <iframe
                src={src()}
                class="w-full h-full border-none"
                title={name()}
              />
            </Match>
            <Match when={props.kind === "video" || props.kind === "audio"}>
              <Playback
                kind={props.kind === "video" ? "video" : "audio"}
                src={src()}
                active={props.active}
              />
            </Match>
          </Switch>
        </div>
      )}
    </Show>
  );
}
