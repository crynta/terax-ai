import {
  renderStillFrame,
  surfaceFrame,
  surfaceOwnsLayer,
} from "@shared/modules/theme/surfaceFrame";
import {
  getWindowInactive,
  subscribeWindowInactive,
} from "@shared/modules/theme/windowActivity";
import { Portal } from "@solidjs/web";
import { createEffect, createSignal, onSettled, Show } from "solid-js";

// The provider keys this component by ID. Every URL and pending callback belongs to that image.
export function SurfaceLayer(props: {
  imageId: string;
  opacity: number;
  blur: number;
}) {
  const [source, setSource] = createSignal<{
    blob: Blob;
    url: string;
    animated: boolean;
  } | null>(null);
  const [visible, setVisible] = createSignal(false);
  const [still, setStill] = createSignal<string | null>(null);
  const [inactive, setInactive] = createSignal(getWindowInactive());
  const [hidden, setHidden] = createSignal(document.hidden);
  const [resizing, setResizing] = createSignal(false);
  let stillUrl: string | undefined;
  onSettled(() => {
    let disposed = false;
    let url: string | undefined;
    let raf = 0;
    let timer: number | undefined;
    const onResize = () => {
      setResizing(true);
      clearTimeout(timer);
      timer = window.setTimeout(() => setResizing(false), 280);
    };
    const onVisibility = () => setHidden(document.hidden);
    const syncActivity = () => setInactive(getWindowInactive());
    const stop = subscribeWindowInactive(syncActivity);
    syncActivity();
    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("resize", onResize, { passive: true });
    const id = props.imageId;
    void import("@shared/modules/theme/bgImageStore")
      .then((m) => m.getBgImage(id))
      .then((blob) => {
        if (disposed || !blob) return;
        url = URL.createObjectURL(blob);
        const animated = ["image/gif", "image/apng", "image/webp"].includes(
          blob.type.toLowerCase(),
        );
        setSource({ blob, url, animated });
        raf = requestAnimationFrame(() => setVisible(true));
      })
      .catch(() => {});
    return () => {
      disposed = true;
      stop();
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("resize", onResize);
      clearTimeout(timer);
      cancelAnimationFrame(raf);
      if (url) URL.revokeObjectURL(url);
      if (stillUrl) URL.revokeObjectURL(stillUrl);
    };
  });
  createEffect(
    () => (inactive() && source()?.animated ? source()?.blob : null),
    (blob) => {
      if (!blob || stillUrl) return;
      let alive = true;
      void renderStillFrame(blob).then((frame) => {
        if (!alive || !frame) return;
        stillUrl = URL.createObjectURL(frame);
        setStill(stillUrl);
      });
      return () => {
        alive = false;
      };
    },
  );

  const frame = () =>
    surfaceFrame({
      animated: source()?.animated ?? false,
      resizing: resizing(),
      documentHidden: hidden(),
      inactive: inactive(),
      hasStill: !!still(),
    });
  const blur = () => !source()?.animated && !resizing() && props.blur > 0;
  return (
    <Show when={source()}>
      {(image) => (
        <Portal>
          <div
            aria-hidden="true"
            class="terax-bg-surface"
            style={{
              position: "fixed",
              inset: "0",
              "z-index": 2147483646,
              "pointer-events": "none",
              "background-image":
                frame() === "hidden"
                  ? "none"
                  : `url(${frame() === "still" ? still() : image().url})`,
              "background-size": "cover",
              "background-position": "center",
              opacity:
                visible() && frame() !== "hidden" ? props.opacity * 0.5 : 0,
              filter: blur() ? `blur(${props.blur}px)` : undefined,
              transform: surfaceOwnsLayer({
                animated: image().animated,
                blurActive: blur(),
                frame: frame(),
              })
                ? "translateZ(0)"
                : undefined,
              transition: "opacity 200ms ease-out",
            }}
          />
        </Portal>
      )}
    </Show>
  );
}
