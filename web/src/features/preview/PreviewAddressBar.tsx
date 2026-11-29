import { ChromePopover } from "@/features/header/ChromePopover";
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
import { isAllowedPreviewUrl } from "./previewUrl";

type PortPreset = {
  port: number;
  label: string;
};

// Curated dev-server ports. Ordered by frontend frequency, then backend.
const PORT_PRESETS: readonly PortPreset[] = [
  { port: 5173, label: "Vite" },
  { port: 5174, label: "Vite (alt)" },
  { port: 3000, label: "Next.js" },
  { port: 3001, label: "Next.js (alt)" },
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
      setNotice("Enter a URL or pick a port preset.");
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
      setNotice(`No server listening on :${port}.`);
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
          class="size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
        >
          <Icon icon={ArrowReloadHorizontalIcon} size={14} strokeWidth={1.75} />
        </Button>
        <ChromePopover
          label="Common dev-server ports"
          menu
          class="max-h-80 min-w-56 p-1"
          trigger={(trigger) => (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              title="Common dev-server ports"
              aria-label="Common dev-server ports"
              aria-haspopup="menu"
              aria-expanded={trigger.open() ? "true" : "false"}
              aria-controls={trigger.id}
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
                <button
                  role="menuitem"
                  type="button"
                  class="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm outline-none hover:bg-accent focus:bg-accent"
                  onClick={() => void tryPort(preset.port)}
                >
                  <span class="flex-1">{preset.label}</span>
                  <span class="text-xs text-muted-foreground">
                    {checkingPort() === preset.port
                      ? "checking…"
                      : `:${preset.port}`}
                  </span>
                </button>
              )}
            </For>
          )}
        </ChromePopover>
        <div class="flex min-w-0 flex-1 items-center">
          <Input
            ref={input}
            value={draft()}
            placeholder="http://localhost:3000"
            spellcheck={false}
            autocomplete="off"
            class="h-7 w-full bg-muted/60 px-2 text-xs placeholder:text-muted-foreground/70 focus-visible:ring-0"
            onInput={(e) => setDraft(e.currentTarget.value)}
            onKeyDown={(e) => {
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
          onClick={() => {
            if (isAllowedPreviewUrl(props.url))
              void openUrl(props.url).catch(console.error);
          }}
          title="Open in system browser"
          class="size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
          disabled={!isAllowedPreviewUrl(props.url)}
        >
          <Icon icon={LinkSquare02Icon} size={14} strokeWidth={1.75} />
        </Button>
      </div>
      <Show when={notice()}>
        <div class="flex items-center gap-1.5 bg-amber-500/8 px-3 py-1 text-[11px] text-amber-600 dark:text-amber-400">
          <span class="truncate">{notice()}</span>
          <button
            type="button"
            onClick={() => setNotice(null)}
            class="ml-auto rounded px-1 text-[10px] opacity-80 hover:bg-accent hover:opacity-100"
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
  return trimmed;
}
