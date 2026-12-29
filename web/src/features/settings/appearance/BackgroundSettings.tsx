import { deleteBgImage, importBgImageFromFile } from "@/features/theme";
import { Button } from "@/ui/button";
import { Slider } from "@/ui/Slider";
import { createSignal, flush, Show } from "solid-js";
import { SettingRow, useSettings } from "../form";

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
      onDragOver={(event) => event.preventDefault()}
      onDrop={(event) => {
        event.preventDefault();
        const file = event.dataTransfer?.files[0];
        if (file) changeImage(file);
      }}
    >
      <SettingRow
        setting="background"
        description={
          hasImage() ? undefined : "Drop a picture here or choose one."
        }
        error={imageError()}
        below={
          <Show when={hasImage()}>
            <div class="grid grid-cols-2 gap-5">
              <div>
                <Slider
                  label="Strength"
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
              </div>
              <div>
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
            </div>
          </Show>
        }
      >
        <Show when={hasImage()}>
          <Button
            variant="ghost"
            size="sm"
            disabled={busy()}
            onClick={() => changeImage()}
          >
            Remove
          </Button>
        </Show>
        <Button
          variant="outline"
          size="sm"
          disabled={busy()}
          onClick={() => input.click()}
        >
          {hasImage() ? "Replace" : "Choose"}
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
      </SettingRow>
    </div>
  );
}
