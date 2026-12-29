import { reportError } from "@/app/close";
import { useTheme } from "@/features/theme/ThemeProvider";
import { Icon } from "@/ui/Icon";
import {
  ArrowRight02Icon,
  ArrowUpRight01Icon,
  ComputerTerminal01Icon,
  CpuIcon,
  GithubIcon,
  Globe02Icon,
  GpuIcon,
  Layout01Icon,
  News01Icon,
} from "@hugeicons/core-free-icons";
import { openUrl } from "@tauri-apps/plugin-opener";
import { For, Show } from "solid-js";

const Mark = () => (
  <img src="/logo.png" alt="" class="wl-logo" draggable={false} />
);

const LOOKS = [
  ["system", "System"],
  ["light", "Light"],
  ["dark", "Dark"],
] as const;

/** A window as small as a stamp, in the colours of one mode. */
const Stamp = (props: { mode: "light" | "dark" }) => (
  <span class="wl-stamp" data-mode={props.mode} aria-hidden="true">
    <i />
    <b>
      <u />
      <u />
      <u />
    </b>
  </span>
);

export function Hello() {
  const theme = useTheme();
  return (
    <div class="wl-intro">
      <Mark />
      <h2>Welcome to Terax</h2>
      <p>The terminal for working with agents</p>
      <div class="wl-looks" role="radiogroup" aria-label="Appearance">
        <For each={LOOKS}>
          {([mode, name]) => (
            <label>
              <input
                type="radio"
                name="wl-look"
                class="sr-only"
                checked={theme.mode === mode}
                onChange={() => void theme.setMode(mode).catch(reportError)}
              />
              <span class="wl-look">
                <Show
                  when={mode === "system"}
                  fallback={<Stamp mode={mode as "light" | "dark"} />}
                >
                  <Stamp mode="light" />
                  <Stamp mode="dark" />
                </Show>
              </span>
              {name}
            </label>
          )}
        </For>
      </div>
    </div>
  );
}

/** What people knew Terax by, and what 1.0 runs on. Checked against 0.8 and this code. */
const MOVED = [
  ["Terminal", "xterm.js", "Native libghostty", ComputerTerminal01Icon],
  ["Rendering", "WebGL", "WebGPU", GpuIcon],
  ["Interface", "React", "Solid 2", Layout01Icon],
  ["Workspace and assistant", "JavaScript", "Rust", CpuIcon],
] as const;

export function Moved() {
  return (
    <div class="wl-intro">
      <Mark />
      <h2>Terax 1.0</h2>
      <p>What changed since 0.8</p>
      <dl class="wl-moved">
        <For each={MOVED}>
          {([what, before, now, icon], index) => (
            <div style={`--at:${index()}`}>
              <dt>
                <Icon icon={icon} size={17} strokeWidth={1.6} />
                {what}
              </dt>
              <dd>{before}</dd>
              <Icon icon={ArrowRight02Icon} size={16} strokeWidth={1.75} />
              <dd>{now}</dd>
            </div>
          )}
        </For>
      </dl>
    </div>
  );
}

const LINKS = [
  [
    "Star on GitHub",
    "crynta/terax-ai",
    GithubIcon,
    "https://github.com/crynta/terax-ai",
  ],
  ["Changelog", "Everything in 1.0", News01Icon, "https://terax.app/changelog"],
  ["Website", "terax.app", Globe02Icon, "https://terax.app"],
] as const;

export function Ready() {
  return (
    <div class="wl-intro">
      <Mark />
      <h2>You are all set</h2>
      <p>Open source, made in the open</p>
      <div class="wl-links">
        <For each={LINKS}>
          {([name, text, icon, url]) => (
            <button
              type="button"
              onClick={() => void openUrl(url).catch(reportError)}
            >
              <Icon icon={icon} size={22} strokeWidth={1.5} />
              <b>{name}</b>
              <small>{text}</small>
              <Icon icon={ArrowUpRight01Icon} size={15} strokeWidth={1.75} />
            </button>
          )}
        </For>
      </div>
    </div>
  );
}
