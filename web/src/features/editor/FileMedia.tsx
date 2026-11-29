import type { WorkspaceEnv } from "@/core/commands";
import { createAssetGrant } from "@/features/preview/assetGrant";
import {
  bindMediaPlayback,
  type MediaPreviewKind,
} from "@shared/modules/editor/lib/mediaPreview";
import {
  getWindowInactive,
  subscribeWindowInactive,
} from "@shared/modules/theme/windowActivity";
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
  const [inactive, setInactive] = createSignal(getWindowInactive());
  const [media, setMedia] = createSignal<HTMLMediaElement>();
  onSettled(() => {
    const sync = () => setInactive(getWindowInactive());
    const stop = subscribeWindowInactive(sync);
    sync();
    return stop;
  });
  const active = () => props.active && !inactive();
  createEffect(
    () => ({ element: media(), active: active() }),
    ({ element, active }) => element && bindMediaPlayback(element, active),
  );
  return (
    <Show
      when={props.kind === "video"}
      fallback={
        // biome-ignore lint/a11y/useMediaCaption: Local file previews cannot assume a caption track.
        <audio
          ref={setMedia}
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
        ref={setMedia}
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
  const grant = createAssetGrant(
    () => props.path,
    () => props.workspace,
  );
  const name = () => props.path.split(/[\\/]/).pop();
  return (
    <Show
      when={grant.urlFor(props.path)}
      fallback={
        <div class="p-4 text-xs text-muted-foreground">
          <Show when={grant.error()} fallback="Loading media preview…">
            {(error) => (
              <>
                <p role="alert">Media preview unavailable: {error()}</p>
                <button
                  type="button"
                  class="mt-2 underline"
                  onClick={grant.retry}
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
