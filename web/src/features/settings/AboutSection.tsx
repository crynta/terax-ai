import { commands, type UpdaterSnapshot_Serialize } from "@/core/commands";
import { useTopic } from "@/core/state";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { GithubIcon, Globe02Icon } from "@hugeicons/core-free-icons";
import { getName, getVersion } from "@tauri-apps/api/app";
import { openUrl } from "@tauri-apps/plugin-opener";
import { arch, platform } from "@tauri-apps/plugin-os";
import { createSignal, onSettled, Show } from "solid-js";
import { SectionHeader, useSettings } from "./form";
const REPO_URL = "https://github.com/crynta/terax-ai";
const WEBSITE = "https://terax.app";

const PLATFORM_LABEL: Record<string, string> = {
  macos: "macOS",
  windows: "Windows",
  linux: "Linux",
  ios: "iOS",
  android: "Android",
  freebsd: "FreeBSD",
};

export function AboutSection() {
  const [version, setVersion] = createSignal("");
  const [name, setName] = createSignal("Terax");
  const [build, setBuild] = createSignal("");
  const topic = useTopic("updater") as { value?: UpdaterSnapshot_Serialize };
  const form = useSettings();
  const status = () => topic.value?.status;
  const checkLabel = () => {
    const update = status();
    switch (update?.kind) {
      case "uptodate":
        return "You're up to date";
      case "error":
        return "Check failed — retry";
      case "checking":
        return "Checking…";
      case "downloading":
        return "Downloading…";
      case "ready":
        return "Restart to install";
      case "available":
        return `Install v${update.update.version}`;
      case "manual-available":
        return `Update to v${update.info.version}`;
      default:
        return "Check for updates";
    }
  };
  const errorMessage = () => {
    const update = status();
    return update?.kind === "error" ? update.message : undefined;
  };
  const progress = () => {
    const update = status();
    if (update?.kind === "downloading" && update.contentLength)
      return `${Math.min(100, Math.round(((update.downloaded ?? 0) / update.contentLength) * 100))}%`;
  };
  const onUpdateClick = () =>
    form.submit(() => {
      const update = status();
      if (update?.kind === "available")
        return commands.updaterDownloadAndInstall();
      if (update?.kind === "manual-available")
        return openUrl(update.info.releaseUrl);
      return commands.updaterCheckNow();
    });
  onSettled(() => {
    form.submit(async () => {
      const [version, name] = await Promise.all([getVersion(), getName()]);
      setVersion(version);
      setName(name);
      try {
        const os = platform();
        setBuild(`${PLATFORM_LABEL[os] ?? os} · ${arch()}`);
      } catch {
        setBuild("");
      }
    });
  });
  return (
    <div class="flex flex-col gap-6">
      <SectionHeader title="About" description="" />

      <div class="flex items-center gap-4 rounded-xl border border-border/60 bg-card/60 p-5">
        <img src="/logo.png" alt="" class="size-12" draggable={false} />
        <div class="flex min-w-0 flex-col">
          <span class="text-[15px] font-semibold tracking-tight">{name()}</span>
          <span class="text-[11px] text-muted-foreground">
            Open-source AI-native terminal emulator
          </span>
          <span class="mt-1 font-mono text-[11px] text-muted-foreground">
            v{version() || "—"}
          </span>
        </div>
      </div>

      <dl class="grid grid-cols-[110px_1fr] gap-y-2.5 text-[12px]">
        <dt class="text-muted-foreground">Build</dt>
        <dd class="font-mono text-[11.5px]">
          {build() ? `${build()} · v${version()}` : `v${version()}`}
        </dd>

        <dt class="text-muted-foreground">Bundle ID</dt>
        <dd class="font-mono text-[11.5px]">app.crynta.terax</dd>

        <dt class="text-muted-foreground">License</dt>
        <dd>Apache 2.0</dd>

        <dt class="text-muted-foreground">Source code</dt>
        <dd>
          <button
            type="button"
            onClick={() => form.submit(() => openUrl(REPO_URL))}
            class="inline-flex items-center gap-1.5 rounded-md text-[12px] underline-offset-2 hover:text-foreground hover:underline"
          >
            <Icon icon={GithubIcon} size={12} strokeWidth={1.75} />
            crynta/terax-ai
          </button>
        </dd>
        <dt class="text-muted-foreground">Website</dt>
        <dd>
          <button
            type="button"
            onClick={() => form.submit(() => openUrl(WEBSITE))}
            class="inline-flex items-center gap-1.5 rounded-md text-[12px] underline-offset-2 hover:text-foreground hover:underline"
          >
            <Icon icon={Globe02Icon} size={12} strokeWidth={1.75} />
            terax.app
          </button>
        </dd>
      </dl>

      <div class="flex flex-col gap-1.5">
        <div class="flex gap-2">
          <Button
            size="sm"
            onClick={onUpdateClick}
            disabled={
              !status() ||
              ["checking", "downloading", "ready"].includes(
                status()?.kind ?? "",
              )
            }
          >
            {checkLabel()}
          </Button>
          <Button
            variant="outline"
            size="sm"
            onClick={() => form.submit(() => openUrl(REPO_URL))}
            class="gap-1.5"
          >
            <Icon icon={GithubIcon} size={12} strokeWidth={1.75} />
            View on GitHub
          </Button>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => form.submit(() => openUrl(`${REPO_URL}/issues/new`))}
          >
            Report an issue
          </Button>
        </div>
        <Show when={errorMessage()}>
          <p class="font-mono text-[10.5px] break-all text-destructive/80">
            {errorMessage()}
          </p>
        </Show>
        <Show when={progress()}>
          <p class="text-[11px] text-muted-foreground">{progress()}</p>
        </Show>
      </div>
    </div>
  );
}
