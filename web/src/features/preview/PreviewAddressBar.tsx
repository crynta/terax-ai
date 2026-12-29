import { MenuItem } from "@/ui/menu-items";
import { DropdownMenu } from "@/ui/menu-popup";
import { Button } from "@/ui/button";
import { Input } from "@/ui/input";
import { Icon } from "@/ui/Icon";
import {
  ArrowReloadHorizontalIcon,
  Globe02Icon,
  LinkSquare02Icon,
} from "@hugeicons/core-free-icons";
import { openUrl } from "@tauri-apps/plugin-opener";
import { createSignal, For, onCleanup, onSettled, Show } from "solid-js";
import { errorText } from "@/core/errorText";
import { toast } from "@/ui/toast";
import { isAllowedPreviewUrl } from "./previewUrl";

type PortPreset = {
  port: number;
  label: string;
};

// Curated dev-server ports. Ordered by frontend frequency, then backend.
const PORT_PRESETS: readonly PortPreset[] = [
  { port: 5173, label: "Vite" },
  { port: 5174, label: "Vite" },
  { port: 3000, label: "Next.js" },
  { port: 3001, label: "Next.js" },
  { port: 4173, label: "Vite preview" },
  { port: 4200, label: "Angular" },
  { port: 4321, label: "Astro" },
  { port: 5500, label: "Live Server" },
  { port: 6006, label: "Storybook" },
  { port: 8080, label: "Webpack" },
  { port: 8081, label: "Metro" },
  { port: 8000, label: "Django / FastAPI" },
  { port: 8888, label: "Jupyter" },
  { port: 5000, label: "Flask" },
  { port: 7860, label: "Gradio" },
  { port: 11434, label: "Ollama" },
];

export function openInBrowser(url: string) {
  void openUrl(url).catch((error) =>
    toast.error("Could not open the browser", {
      description: errorText(error),
    }),
  );
}

export function PreviewAddressBar(props: {
  url: string;
  visible: boolean;
  onSubmit(url: string): void;
  onReload(): void;
}) {
  let input!: HTMLInputElement;
  const [draft, setDraft] = createSignal(() => props.url);
  const [notice, setNotice] = createSignal<string | null>(null);
  const [checkingPort, setCheckingPort] = createSignal<number | null>(null);
  let request = 0;
  onCleanup(() => {
    ++request;
  });
  onSettled(() => {
    if (!props.url && props.visible) {
      input.focus();
      input.select();
    }
  });

  function submit() {
    ++request;
    setCheckingPort(null);
    const next = normalizeUrl(draft());
    if (!next) {
      setNotice("Type an address or pick a port.");
      return;
    }
    if (!isAllowedPreviewUrl(next)) {
      setNotice("This is not an address a preview can show.");
      return;
    }
    setNotice(null);
    if (next !== props.url) props.onSubmit(next);
    else props.onReload();
  }

  async function tryPort(port: number) {
    const generation = ++request;
    setNotice(null);
    setCheckingPort(port);
    const url = `http://localhost:${port}`;
    const ok = await probeUrl(url);
    if (generation !== request) return;
    setCheckingPort(null);
    if (!ok) {
      setNotice(`Nothing is running on port ${port}.`);
      return;
    }
    setDraft(url);
    props.onSubmit(url);
  }

  return (
    <div class="shrink-0 border-b border-border/60">
      <div class="flex h-9 items-center gap-1 bg-card/40 px-1.5">
        <Button
          type="button"
          variant="ghost"
          size="icon"
          onClick={props.onReload}
          title="Reload"
          aria-label="Reload"
          disabled={!props.url}
          class="size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
        >
          <Icon icon={ArrowReloadHorizontalIcon} size={14} strokeWidth={1.75} />
        </Button>
        <DropdownMenu
          label="Ports of local servers"
          class="[--menu-content-min-width:14rem] [--menu-content-max-height:20rem]"
          trigger={(trigger) => (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              title="Ports of local servers"
              aria-label="Ports of local servers"
              aria-haspopup="menu"
              aria-expanded={trigger.open() ? "true" : "false"}
              aria-controls={trigger.id}
              id={trigger.triggerId}
              onKeyDown={trigger.onKeyDown}
              onClick={trigger.toggle}
              class="h-7 shrink-0 gap-1 rounded-md px-1.5 text-[11px] text-muted-foreground hover:bg-accent hover:text-foreground"
            >
              <Icon icon={Globe02Icon} size={13} strokeWidth={1.75} />
              <span class="hidden sm:inline">Ports</span>
            </Button>
          )}
        >
          {() => (
            <For each={PORT_PRESETS}>
              {(preset) => (
                <MenuItem keepOpen onSelect={() => void tryPort(preset.port)}>
                  <span class="flex-1">{preset.label}</span>
                  <span class="text-xs text-muted-foreground">
                    {checkingPort() === preset.port
                      ? "Checking…"
                      : `:${preset.port}`}
                  </span>
                </MenuItem>
              )}
            </For>
          )}
        </DropdownMenu>
        <div class="flex min-w-0 flex-1 items-center">
          <Input
            ref={input}
            value={draft()}
            aria-label="Address"
            placeholder="http://localhost:3000"
            spellcheck={false}
            autocomplete="off"
            class="h-7 w-full bg-muted/60 px-2 text-xs placeholder:text-muted-foreground focus-visible:ring-0"
            onInput={(e) => setDraft(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.isComposing || e.keyCode === 229) return;
              if (e.key === "Enter") {
                e.preventDefault();
                submit();
              } else if (e.key === "Escape") {
                e.preventDefault();
                setDraft(props.url);
                input.blur();
              }
            }}
          />
        </div>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          onClick={() => openInBrowser(props.url)}
          title="Open in browser"
          aria-label="Open in browser"
          class="size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
          disabled={!isAllowedPreviewUrl(props.url)}
        >
          <Icon icon={LinkSquare02Icon} size={14} strokeWidth={1.75} />
        </Button>
      </div>
      <Show when={notice()}>
        <div class="flex items-center gap-1.5 bg-amber-500/8 px-3 py-1 text-[11px] text-amber-700 dark:text-amber-400">
          <span class="truncate">{notice()}</span>
          <button
            type="button"
            onClick={() => setNotice(null)}
            class="ml-auto shrink-0 rounded px-1 outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50"
          >
            Dismiss
          </button>
        </div>
      </Show>
    </div>
  );
}

async function probeUrl(url: string): Promise<boolean> {
  try {
    await fetch(url, {
      method: "GET",
      mode: "no-cors",
      cache: "no-store",
      signal: AbortSignal.timeout(900),
    });
    return true;
  } catch {
    return false;
  }
}

function normalizeUrl(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (/^https?:\/\//i.test(trimmed)) return trimmed;
  if (/^localhost(:|\/|$)/i.test(trimmed)) return `http://${trimmed}`;
  if (/^\d{1,3}(\.\d{1,3}){3}(:|\/|$)/.test(trimmed))
    return `http://${trimmed}`;
  if (/^[\w.-]+\.[a-z]{2,}/i.test(trimmed)) return `https://${trimmed}`;
  if (/^[\w-]+:\d+(\/|$)/.test(trimmed)) return `http://${trimmed}`;
  return trimmed;
}
