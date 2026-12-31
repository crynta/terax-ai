import { readFileSync } from "node:fs";
import { URL as FileURL } from "node:url";
import { cleanup, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ThemeProvider, useTheme } from "../ThemeProvider";

const ipc = vi.hoisted(() => ({
  invoke: vi.fn(),
  useTopic: vi.fn(),
  applyVibrancy: vi.fn(),
  getBgImage: vi.fn(),
  renderStillFrame: vi.fn(),
}));
vi.mock("@/core/state", () => ({ useTopic: ipc.useTopic }));
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  isTauri: () => true,
  invoke: ipc.invoke,
}));
vi.mock("@/features/theme/vibrancy", () => ({
  applyVibrancy: ipc.applyVibrancy,
}));
vi.mock("@/features/theme/bgImageStore", () => ({
  getBgImage: ipc.getBgImage,
}));

vi.mock("@/features/theme/surfaceFrame", async (original) => ({
  ...(await original<typeof import("@/features/theme/surfaceFrame")>()),
  renderStillFrame: ipc.renderStillFrame,
}));

let media: EventTarget;
beforeEach(() => {
  vi.resetAllMocks();
  media = new EventTarget();
  vi.stubGlobal("matchMedia", () => Object.assign(media, { matches: false }));
});
afterEach(() => {
  cleanup();
  localStorage.clear();
  document.documentElement.className = "";
  document.documentElement.style.colorScheme = "";
  vi.unstubAllGlobals();
});

function mount(mainWindow = false) {
  const [prefs, setPrefs] = createSignal<Record<string, unknown>>();
  const [themes, setThemes] = createSignal<unknown[]>([]);
  ipc.useTopic.mockImplementation((name) => ({
    get value() {
      return name === "settings" ? prefs() : themes();
    },
  }));
  let theme!: ReturnType<typeof useTheme>;
  function Probe() {
    theme = useTheme();
    return (
      <output>
        {theme.resolvedMode} {theme.activeTheme.id}
      </output>
    );
  }
  const view = render(() => (
    <ThemeProvider mainWindow={mainWindow}>
      <Probe />
    </ThemeProvider>
  ));
  return { view, theme, setPrefs, setThemes };
}

it("hydrates both topic snapshots and keeps hover previews out of persistent settings", async () => {
  localStorage.setItem("terax-ui-theme-shadow", "dark");
  localStorage.setItem("terax-ui-theme-id-shadow", "kanagawa");
  const { theme, setPrefs, setThemes, view } = mount();
  expect(view.container.textContent).toBe("dark kanagawa");
  expect(ipc.useTopic.mock.calls).toEqual([["settings"], ["themes:custom"]]);
  setPrefs({ theme: "light", themeId: "custom-one", windowVibrancy: true });
  setThemes([
    {
      id: "custom-one",
      name: "Custom",
      variants: { light: { colors: { primary: "#fab123" } } },
    },
  ]);
  flush();
  const root = document.documentElement;
  expect(root.classList.contains("light")).toBe(true);
  expect(root.style.colorScheme).toBe("light");
  expect(root.style.getPropertyValue("--primary")).toBe("#fab123");
  theme.previewThemeId("nord");
  flush();
  expect(theme.activeTheme.id).toBe("nord");
  expect(localStorage.getItem("terax-ui-theme-id-shadow")).toBe("custom-one");
  expect(ipc.invoke).not.toHaveBeenCalled();
  theme.previewThemeId(null);
  flush();
  expect(root.style.getPropertyValue("--primary")).toBe("#fab123");
  await theme.setMode("system");
  await theme.setThemeId("terax-default");
  expect(ipc.invoke.mock.calls).toEqual([
    [
      "settings_update",
      { patch: { theme: "system" }, durable: null },
      undefined,
    ],
    [
      "settings_update",
      { patch: { themeId: "terax-default" }, durable: null },
      undefined,
    ],
  ]);
  setPrefs({ theme: "system", themeId: "terax-default", windowVibrancy: true });
  flush();
  media.dispatchEvent(Object.assign(new Event("change"), { matches: true }));
  flush();
  expect(view.container.textContent).toBe("dark terax-default");
  expect(root.style.colorScheme).toBe("dark");
  expect(root.style.getPropertyValue("--primary")).toBe("");
  expect(root.style.getPropertyValue("--terminal-background")).toBe("");
  expect(ipc.applyVibrancy).not.toHaveBeenCalled();
});

it("preserves a newer preview when a previous selection finishes saving", async () => {
  const { theme, setPrefs } = mount();
  let acknowledge!: () => void;
  ipc.invoke.mockImplementationOnce(
    () =>
      new Promise<void>((resolve) => {
        acknowledge = resolve;
      }),
  );
  theme.previewThemeId("nord");
  const saving = theme.setThemeId("nord");
  theme.previewThemeId("kanagawa");
  setPrefs({ theme: "dark", themeId: "nord" });
  acknowledge();
  await saving;
  flush();
  expect(theme.activeTheme.id).toBe("kanagawa");
  theme.previewThemeId(null);
  flush();
  expect(theme.activeTheme.id).toBe("nord");
});

it("updates the native main-window backdrop after hydration and on preview", () => {
  const { setPrefs, theme } = mount(true);
  expect(ipc.applyVibrancy).not.toHaveBeenCalled();
  setPrefs({ theme: "dark", themeId: "terax-default", windowVibrancy: true });
  flush();
  expect(ipc.applyVibrancy).toHaveBeenLastCalledWith(
    true,
    true,
    "terax-default",
    false,
  );
  theme.previewThemeId("kanagawa");
  flush();
  expect(ipc.applyVibrancy).toHaveBeenLastCalledWith(
    true,
    true,
    "kanagawa",
    false,
  );
  theme.previewThemeId("graffite-glass");
  flush();
  expect(ipc.applyVibrancy).toHaveBeenLastCalledWith(
    true,
    true,
    "graffite-glass",
    true,
  );
});

it("releases background URLs and discards stale IndexedDB reads when the image changes", async () => {
  const createObjectURL = vi.fn(() => "blob:test-current");
  const revokeObjectURL = vi.fn();
  class ImageURL extends URL {
    static createObjectURL = createObjectURL;
    static revokeObjectURL = revokeObjectURL;
  }
  vi.stubGlobal("URL", ImageURL);
  let finish!: (blob: Blob) => void;
  ipc.getBgImage
    .mockImplementationOnce(
      () =>
        new Promise<Blob>((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValue(new Blob(["current"], { type: "image/png" }));
  const { setPrefs, view } = mount();
  const show = (id: string) =>
    setPrefs({
      backgroundKind: "image",
      backgroundImageId: id,
      backgroundBlur: 5,
    });
  show("old");
  flush();
  await vi.waitFor(() => expect(ipc.getBgImage).toHaveBeenCalledWith("old"));
  show("current");
  flush();
  await vi.waitFor(() =>
    expect(
      document.querySelector<HTMLElement>(".terax-bg-surface")?.style.opacity,
    ).toBe("0.25"),
  );
  finish(new Blob(["old"], { type: "image/gif" }));
  await Promise.resolve();
  expect(createObjectURL).toHaveBeenCalledTimes(1);
  expect(
    document.querySelector<HTMLElement>(".terax-bg-surface")?.style.filter,
  ).toBe("blur(5px)");
  view.unmount();
  expect(revokeObjectURL).toHaveBeenCalledWith("blob:test-current");
  expect(document.querySelector(".terax-bg-surface")).toBeNull();
});

it("reuses a frozen frame while inactive and releases both image URLs on removal", async () => {
  const animated = new Blob(["animated"], { type: "image/gif" });
  const still = new Blob(["still"], { type: "image/png" });
  const revoke = vi.fn();
  class ImageURL extends URL {
    static createObjectURL = (blob: Blob) =>
      blob === animated ? "blob:animated" : "blob:still";
    static revokeObjectURL = revoke;
  }
  vi.stubGlobal("URL", ImageURL);
  ipc.getBgImage.mockResolvedValue(animated);
  ipc.renderStillFrame.mockResolvedValue(still);
  const { setPrefs } = mount();
  setPrefs({
    backgroundKind: "image",
    backgroundImageId: "animated",
    backgroundBlur: 12,
  });
  flush();
  const background = () =>
    document.querySelector<HTMLElement>(".terax-bg-surface")?.style
      .backgroundImage;
  await vi.waitFor(() => expect(background()).toContain("blob:animated"));
  window.dispatchEvent(new Event("blur"));
  flush();
  await vi.waitFor(() => expect(background()).toContain("blob:still"));
  window.dispatchEvent(new Event("focus"));
  flush();
  expect(background()).toContain("blob:animated");
  window.dispatchEvent(new Event("blur"));
  flush();
  expect(background()).toContain("blob:still");
  expect(ipc.renderStillFrame).toHaveBeenCalledTimes(1);
  window.dispatchEvent(new Event("resize"));
  flush();
  expect(background()).toBe("none");
  setPrefs({ backgroundKind: "none" });
  flush();
  expect(revoke.mock.calls).toEqual([["blob:animated"], ["blob:still"]]);
});

it("renders the same pre-paint script in both windows", () => {
  const prepaint = (name: string) =>
    readFileSync(
      new FileURL(`../../../../${name}`, import.meta.url),
      "utf8",
    ).match(/<script>[\s\S]*?<\/script>/)?.[0];
  const main = prepaint("index.html");
  expect(main).toContain("terax-ui-theme-shadow");
  expect(main).toContain("style.colorScheme = resolved");
  expect(prepaint("settings.html")).toBe(main);
});

it("keeps the committed theme visible until the settings stream catches up and reverts a failed save", async () => {
  const { theme, setPrefs } = mount();
  setPrefs({ themeId: "terax-default" });
  flush();
  theme.previewThemeId("nord");
  flush();
  const saving = theme.setThemeId("nord");
  flush();
  expect(theme.activeTheme.id).toBe("nord");
  await saving;
  flush();
  expect(theme.activeTheme.id).toBe("nord");
  setPrefs({ themeId: "nord" });
  flush();
  setPrefs({ themeId: "kanagawa" });
  flush();
  expect(theme.activeTheme.id).toBe("kanagawa");
  ipc.invoke.mockRejectedValueOnce(new Error("Write failed"));
  const failed = theme.setThemeId("nord");
  flush();
  expect(theme.activeTheme.id).toBe("nord");
  await expect(failed).rejects.toThrow("Write failed");
  flush();
  expect(theme.activeTheme.id).toBe("kanagawa");
});
