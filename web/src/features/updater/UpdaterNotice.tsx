import {
  commands,
  type ManualUpdateInfo,
  type UpdaterSnapshot_Serialize,
} from "@/core/commands";
import { useTopic } from "@/core/state";
import { writeClipboardText } from "@/core/textClipboard";
import { Button } from "@/ui/button";
import { Dialog } from "@/ui/dialog";
import { Progress } from "@/ui/progress";
import { openUrl } from "@tauri-apps/plugin-opener";
import { arch } from "@tauri-apps/plugin-os";
import {
  createMemo,
  createSignal,
  For,
  Match,
  onCleanup,
  Show,
  Switch,
} from "solid-js";

const distros = [
  { key: "arch", label: "Arch" },
  { key: "debian", label: "Debian / Ubuntu" },
  { key: "fedora", label: "Fedora / RHEL" },
] as const;
type Distro = (typeof distros)[number]["key"];

const NATIVE_ARCH = (() => {
  try {
    return arch();
  } catch {
    return "";
  }
})();

// Tauri names 64-bit ARM packages arm64 (deb) and aarch64 (rpm).
export function distroCommand(
  distro: Distro,
  version: string,
  nativeArch: string,
): string {
  const arm = nativeArch === "aarch64";
  const debArch = arm ? "arm64" : "amd64";
  const rpmArch = arm ? "aarch64" : "x86_64";
  switch (distro) {
    case "arch":
      return "yay -S terax-bin";
    case "debian":
      return `sudo apt install ./Terax_${version}_${debArch}.deb`;
    case "fedora":
      return `sudo dnf install ./Terax-${version}-1.${rpmArch}.rpm`;
  }
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function UpdaterNotice() {
  const topic = useTopic("updater") as { value?: UpdaterSnapshot_Serialize };
  const status = createMemo(() => {
    const status = topic.value?.status;
    switch (status?.kind) {
      case "available":
      case "manual-available":
      case "downloading":
      case "ready":
        return status;
    }
  });
  const [submitting, setSubmitting] = createSignal(false);
  const dismiss = () => {
    const kind = status()?.kind;
    if (
      !submitting() &&
      (kind === "available" || kind === "manual-available")
    ) {
      void commands.updaterDismiss().catch(console.error);
    }
  };
  const install = () => {
    if (submitting() || status()?.kind !== "available") return;
    setSubmitting(true);
    void commands
      .updaterDownloadAndInstall()
      .catch(console.error)
      .finally(() => setSubmitting(false));
  };
  const title = () => {
    const update = status();
    switch (update?.kind) {
      case "available":
        return `Terax v${update.update.version} is available`;
      case "manual-available":
        return `Terax v${update.info.version} is available`;
      case "downloading":
        return "Downloading update…";
      case "ready":
        return "Update ready";
      default:
        return "";
    }
  };
  const available = () => {
    const update = status();
    return update?.kind === "available" ? update.update : undefined;
  };
  const manual = () => {
    const update = status();
    return update?.kind === "manual-available" ? update.info : undefined;
  };
  const download = () => {
    const update = status();
    return update?.kind === "downloading" ? update : undefined;
  };

  return (
    <Show when={status()}>
      <Dialog
        wide
        title={title()}
        onDismiss={dismiss}
        showCloseButton={status()?.kind !== "downloading"}
      >
        <Switch>
          <Match when={available()}>
            {(update) => (
              <>
                <p class="text-sm text-muted-foreground">
                  {update().body || "A new version is ready to install."}
                </p>
                <div class="flex justify-end gap-2">
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    onClick={dismiss}
                    disabled={submitting()}
                  >
                    Later
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    onClick={install}
                    disabled={submitting()}
                  >
                    Install &amp; restart
                  </Button>
                </div>
              </>
            )}
          </Match>
          <Match when={manual()}>
            {(info) => <ManualUpdate info={info()} onDismiss={dismiss} />}
          </Match>
          <Match when={download()}>
            {(progress) => (
              <DownloadProgress
                downloaded={progress().downloaded ?? 0}
                total={progress().contentLength}
              />
            )}
          </Match>
          <Match when={status()?.kind === "ready"}>
            <p class="text-sm text-muted-foreground">
              Restart Terax to finish installing.
            </p>
          </Match>
        </Switch>
      </Dialog>
    </Show>
  );
}

function DownloadProgress(props: { downloaded: number; total: number | null }) {
  const percent = () =>
    props.total ? Math.min(100, (props.downloaded / props.total) * 100) : null;
  return (
    <>
      <p class="text-sm text-muted-foreground">
        {percent() == null
          ? formatBytes(props.downloaded)
          : `${percent()?.toFixed(0)}% — ${formatBytes(props.downloaded)}`}
      </p>
      <Progress
        aria-label="Download progress"
        value={percent()}
        class={percent() == null ? "mt-2 animate-pulse" : "mt-2"}
      />
    </>
  );
}

function ManualUpdate(props: {
  info: ManualUpdateInfo;
  onDismiss: () => void;
}) {
  const [distro, setDistro] = createSignal<Distro>("arch");
  const [copied, setCopied] = createSignal(false);
  const command = () =>
    distroCommand(distro(), props.info.version, NATIVE_ARCH);
  let timeout: ReturnType<typeof setTimeout> | undefined;
  let active = true;
  onCleanup(() => {
    clearTimeout(timeout);
    active = false;
  });
  const copy = async () => {
    try {
      const text = command();
      await writeClipboardText(text);
      if (!active || command() !== text) return;
      clearTimeout(timeout);
      setCopied(true);
      timeout = setTimeout(() => setCopied(false), 1500);
    } catch (error) {
      console.error(error);
    }
  };

  return (
    <>
      <p class="text-sm text-muted-foreground">
        You're on v{props.info.currentVersion}. Pick your distro and run the
        command, or grab the package from GitHub.
      </p>
      <div class="mt-2 flex flex-col gap-2">
        <fieldset class="flex gap-1 rounded-md bg-muted/40 p-1">
          <legend class="sr-only">Linux distribution</legend>
          <For each={distros}>
            {(option) => (
              <button
                type="button"
                aria-pressed={distro() === option.key ? "true" : "false"}
                onClick={() => {
                  setDistro(option.key);
                  setCopied(false);
                }}
                class={`flex-1 rounded px-2 py-1 text-[11px] transition-colors ${distro() === option.key ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground"}`}
              >
                {option.label}
              </button>
            )}
          </For>
        </fieldset>
        <div class="flex items-center gap-2 rounded-md border border-border/60 bg-muted/40 px-3 py-2 font-mono text-[12px]">
          <span class="flex-1 select-all">$ {command()}</span>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            class="h-7 px-2 text-[11px]"
            onClick={() => void copy()}
          >
            {copied() ? "Copied" : "Copy"}
          </Button>
        </div>
      </div>
      <div class="flex justify-end gap-2">
        <Button
          type="button"
          variant="ghost"
          size="sm"
          onClick={() => props.onDismiss()}
        >
          Later
        </Button>
        <Button
          type="button"
          size="sm"
          onClick={() =>
            void openUrl(props.info.releaseUrl).catch(console.error)
          }
        >
          Download package
        </Button>
      </div>
    </>
  );
}
