import { commands } from "@/core/commands";
import { useTopic } from "@/core/state";
import { IS_MAC, USE_CUSTOM_WINDOW_CONTROLS } from "@/core/platform";
import { bindTerminalWindowFocus } from "@/core/renderScheduling";
import { subscribeWindowPresentation } from "@/core/windowPresentation";
import { applyTheme, clearTheme } from "@/features/theme/applyTheme";
import { installLivePageResizeInBrowser } from "@/features/theme/livePageResize";
import { getBuiltinTheme, getDefaultTheme } from "@/features/theme/themes";
import {
  DEFAULT_THEME_ID,
  type Theme,
  type ThemeMode,
} from "@/features/theme/types";
import { themeSelectionPatch } from "@/features/theme/themeSelection";
import { validateTheme } from "@/features/theme/validateTheme";
import { applyVibrancy } from "@/features/theme/vibrancy";
import {
  bindDomWindowFocus,
  installWindowActivity,
} from "@/features/theme/windowActivity";
import { isTauri } from "@tauri-apps/api/core";
import {
  createContext,
  createEffect,
  createMemo,
  createSignal,
  type Element,
  onCleanup,
  onSettled,
  Show,
  useContext,
} from "solid-js";
import { SurfaceLayer } from "./SurfaceLayer";

type Mode = ThemeMode | "system";
const MODE_KEY = "terax-ui-theme-shadow";
const THEME_KEY = "terax-ui-theme-id-shadow";
const KIND_KEY = "terax-ui-bg-kind-shadow";
const IMAGE_KEY = "terax-ui-bg-image-shadow";

function readShadow(key: string) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeShadow(key: string, value: string | null) {
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    /* Storage is optional for pre-paint. */
  }
}

function isMode(value: unknown): value is Mode {
  return value === "dark" || value === "light" || value === "system";
}

type ThemeState = {
  readonly mode: Mode;
  readonly resolvedMode: ThemeMode;
  readonly themeId: string;
  readonly activeTheme: Theme;
  readonly customThemes: readonly Theme[];
  setMode(mode: Mode): Promise<void>;
  setThemeId(id: string): Promise<void>;
  previewThemeId(id: string | null): void;
};

const ThemeContext = createContext<ThemeState>();

export function useTheme() {
  return useContext(ThemeContext);
}

export function ThemeProvider(props: {
  children?: Element;
  mainWindow?: boolean;
  defaultMode?: Mode;
}) {
  const native = isTauri();
  const settings = native ? useTopic("settings") : undefined;
  const themes = native ? useTopic("themes:custom") : undefined;
  const preferences = () => {
    const value = settings?.value;
    return value && typeof value === "object" && !Array.isArray(value)
      ? (value as Readonly<Record<string, unknown>>)
      : undefined;
  };

  const initialMode = readShadow(MODE_KEY);
  const [localMode, setLocalMode] = createSignal<Mode>(
    isMode(initialMode) ? initialMode : (props.defaultMode ?? "system"),
  );
  const [localId, setLocalId] = createSignal(
    readShadow(THEME_KEY) ?? DEFAULT_THEME_ID,
  );
  const [pendingId, setPendingId] = createSignal<{
    id: string;
    saved: boolean;
  }>();
  let themeWrite = 0;
  const [preview, setPreview] = createSignal<string | null>(null);
  const media = window.matchMedia("(prefers-color-scheme: dark)");
  const [systemDark, setSystemDark] = createSignal(media.matches);
  const onChange = (event: MediaQueryListEvent) => setSystemDark(event.matches);
  media.addEventListener("change", onChange);
  onCleanup(() => media.removeEventListener("change", onChange));

  const mode = createMemo(() => {
    const pref = preferences()?.theme;
    return isMode(pref) ? pref : localMode();
  });
  const storedId = () => {
    const id = preferences()?.themeId;
    return typeof id === "string" ? id : localId();
  };
  const themeId = createMemo(() => pendingId()?.id ?? storedId());
  createEffect(
    () => {
      const pending = pendingId();
      return pending?.saved && preferences()?.themeId === pending.id;
    },
    (acknowledged) => {
      if (acknowledged) setPendingId(undefined);
    },
  );
  const resolved = createMemo(() => {
    const pref = mode();
    return pref === "system" ? (systemDark() ? "dark" : "light") : pref;
  });
  const custom = createMemo(() => {
    const value = themes?.value;
    return Array.isArray(value)
      ? value.flatMap((entry) => {
          const result = validateTheme(entry);
          return result.ok ? [result.theme] : [];
        })
      : [];
  });
  const active = createMemo(() => {
    const id = preview() ?? themeId();
    return (
      custom().find((t) => t.id === id) ??
      getBuiltinTheme(id) ??
      getDefaultTheme()
    );
  });

  createEffect(mode, (value) => {
    writeShadow(MODE_KEY, value);
  });
  createEffect(themeId, (value) => {
    writeShadow(THEME_KEY, value);
  });
  createEffect(
    () => [resolved(), active()] as const,
    ([appearance, theme]) => {
      const root = document.documentElement;
      root.style.colorScheme = appearance;
      root.classList.toggle("dark", appearance === "dark");
      root.classList.toggle("light", appearance === "light");
      if (theme.id === DEFAULT_THEME_ID) clearTheme();
      else applyTheme(theme, appearance);
    },
  );

  createEffect(
    () =>
      [
        preferences()?.windowVibrancy,
        resolved(),
        active().id,
        active().vibrancy?.sidebar === true,
      ] as const,
    ([enabled, appearance, id, glass]) => {
      if (props.mainWindow && typeof enabled === "boolean")
        void applyVibrancy(enabled, appearance === "dark", id, glass);
    },
  );
  onSettled(() => {
    if (USE_CUSTOM_WINDOW_CONTROLS)
      document.documentElement.dataset.chrome = "borderless";
    const stopActivity = installWindowActivity({
      root: document.documentElement,
      doc: document,
      bindFocus: props.mainWindow
        ? bindTerminalWindowFocus
        : bindDomWindowFocus,
      subscribePresentation:
        native && props.mainWindow ? subscribeWindowPresentation : undefined,
    });
    const stopResizing =
      props.mainWindow && IS_MAC ? installLivePageResizeInBrowser() : undefined;
    return () => {
      stopResizing?.();
      stopActivity();
      clearTheme();
    };
  });

  const cachedImage =
    readShadow(KIND_KEY) === "image" ? readShadow(IMAGE_KEY) : null;
  const image = createMemo(() => {
    const prefs = preferences();
    if (!prefs) return cachedImage;
    return prefs.backgroundKind === "image" &&
      typeof prefs.backgroundImageId === "string"
      ? prefs.backgroundImageId
      : null;
  });
  createEffect(
    () =>
      [
        preferences()?.backgroundKind,
        preferences()?.backgroundImageId,
      ] as const,
    ([kind, id]) => {
      if (kind === "image" || kind === "none") {
        writeShadow(KIND_KEY, kind);
        writeShadow(IMAGE_KEY, typeof id === "string" ? id : null);
      }
    },
  );

  const value: ThemeState = {
    get mode() {
      return mode();
    },
    get resolvedMode() {
      return resolved();
    },
    get themeId() {
      return themeId();
    },
    get activeTheme() {
      return active();
    },
    get customThemes() {
      return custom();
    },
    previewThemeId: setPreview,
    async setMode(next) {
      if (native) await commands.settingsUpdate({ theme: next }, null);
      else setLocalMode(next);
    },
    async setThemeId(id) {
      setPreview(null);
      if (!native) {
        setLocalId(id);
        return;
      }
      const write = ++themeWrite;
      setPendingId({ id, saved: false });
      try {
        const picked = custom().find((t) => t.id === id) ?? getBuiltinTheme(id);
        await commands.settingsUpdate(
          themeSelectionPatch(
            id,
            picked,
            preferences()?.windowVibrancy === true,
          ),
          null,
        );
        if (write === themeWrite) setPendingId({ id, saved: true });
      } catch (error) {
        if (write === themeWrite) setPendingId(undefined);
        throw error;
      }
    },
  };
  return (
    <ThemeContext value={value}>
      <Show when={image()} keyed>
        {(id) => (
          <SurfaceLayer
            imageId={id}
            opacity={Number(preferences()?.backgroundOpacity ?? 0.5)}
            blur={Number(preferences()?.backgroundBlur ?? 0)}
          />
        )}
      </Show>
      {props.children}
    </ThemeContext>
  );
}
