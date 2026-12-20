import { deleteBgImage, importBgImageFromFile } from "@/features/theme";
import { Button } from "@/ui/button";
import { Slider } from "@/ui/Slider";
import { createSignal, flush, Show } from "solid-js";
import { SettingsError, useSettings } from "../form";

export function BackgroundSettings() {
  const settings = useSettings();
  const [imageError, setImageError] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const hasImage = () =>
    settings.prefs.backgroundKind === "image" &&
    !!settings.prefs.backgroundImageId;
  const opacity = () => settings.prefs.backgroundOpacity ?? 0.5;
  let input!: HTMLInputElement;

  const changeImage = (file?: File) => {
    // A drop can arrive before the first change has disabled the picker.
    flush();
    if (busy()) return;
    setImageError("");
    setBusy(true);
    settings.submit(async () => {
      try {
        const previous = settings.prefs.backgroundImageId;
        const next = file ? (await importBgImageFromFile(file)).id : null;
        // A durable write can fail after Rust publishes the new value.
        // Keep both blobs in that case so either snapshot still resolves.
        await settings.update(
          { backgroundKind: next ? "image" : "none", backgroundImageId: next },
          true,
          null,
        );
        if (previous && previous !== next)
          await deleteBgImage(previous).catch(() => undefined);
      } finally {
        setBusy(false);
      }
    }, setImageError);
  };

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: The file picker provides the keyboard alternative to drag and drop.
    <div
      class="flex flex-col gap-2"
      onDragOver={(event) => event.preventDefault()}
      onDrop={(event) => {
        event.preventDefault();
        const file = event.dataTransfer?.files[0];
        if (file) changeImage(file);
      }}
    >
      <div class="flex items-center justify-between">
        <span class="text-[11px] font-medium tracking-tight text-muted-foreground">
          Background
        </span>
        <div class="flex items-center gap-2">
          <Show when={hasImage()}>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              class="h-7 px-2 text-[11px] text-muted-foreground hover:text-destructive"
              disabled={busy()}
              onClick={() => changeImage()}
            >
              Remove
            </Button>
          </Show>
          <Button
            type="button"
            variant="outline"
            size="sm"
            class="h-7 px-2 text-[11px]"
            disabled={busy()}
            onClick={() => input.click()}
          >
            {hasImage() ? "Replace image" : "Choose image"}
          </Button>
          <input
            ref={input}
            aria-label="Background image"
            type="file"
            accept="image/*"
            hidden
            onChange={(event) => {
              const file = event.currentTarget.files?.[0];
              if (file) changeImage(file);
              event.currentTarget.value = "";
            }}
          />
        </div>
      </div>
      <SettingsError message={imageError()} />
      <Show
        when={hasImage()}
        fallback={
          <p class="text-[11px] text-muted-foreground">
            Drop an image here or pick one. Stored locally; doesn't affect the
            default look until set.
          </p>
        }
      >
        <div class="flex flex-col gap-3 rounded-lg border border-border/60 p-3">
          <Slider
            label="Opacity"
            min={0}
            max={1}
            step={0.01}
            value={opacity()}
            revision={settings.prefs.revision}
            formatValue={(value) => `${Math.round(value * 100)}%`}
            onValueChange={(backgroundOpacity) =>
              settings.updateWithRevision({ backgroundOpacity })
            }
          />
          <Slider
            label="Blur"
            min={0}
            max={64}
            step={1}
            value={settings.prefs.backgroundBlur}
            revision={settings.prefs.revision}
            formatValue={(value) => `${value}px`}
            onValueChange={(backgroundBlur) =>
              settings.updateWithRevision({ backgroundBlur })
            }
          />
        </div>
      </Show>
    </div>
  );
}
