import type { EditorFileVersion, WorkspaceEnv } from "@/core/commands";
import { errorText } from "@/core/errorText";
import { PaneLoading, PaneMessage } from "@/ui/PaneMessage";
import { createAssetGrant } from "@/core/assetGrant";
import {
  bindMediaPlayback,
  type MediaPreviewKind,
} from "@/features/editor/lib/mediaPreview";
import { getWindowInactive, subscribeWindowInactive } from "@/features/theme";
import {
  createEffect,
  createMemo,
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

function sameWorkspace(
  a: WorkspaceEnv | null,
  b: WorkspaceEnv | null,
): boolean {
  if (a === b) return true;
  if (!a || !b || a.kind !== b.kind) return false;
  return a.kind !== "wsl" || (b.kind === "wsl" && a.distro === b.distro);
}

export function FileMedia(props: {
  kind: MediaPreviewKind;
  path: string;
  pdfVersion?: EditorFileVersion;
  retry?: () => void;
  workspace: WorkspaceEnv | null;
  active: boolean;
}) {
  const workspace = createMemo(() => props.workspace, {
    equals: sameWorkspace,
  });
  const grant = createAssetGrant(
    () => props.path,
    workspace,
    () => props.pdfVersion,
  );
  const name = () => props.path.split(/[\\/]/).pop();
  return (
    <Show
      when={grant.urlFor(props.path)}
      fallback={
        <Show when={grant.error()} fallback={<PaneLoading />}>
          {(error) => (
            <PaneMessage
              failed
              title="Could not show this file"
              detail={errorText(error())}
              action={{ label: "Retry", run: props.retry ?? grant.retry }}
            />
          )}
        </Show>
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
