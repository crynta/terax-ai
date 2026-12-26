import { askLimits, limitsAsked } from "@/features/settings/navigation";
import { SettingsWindow } from "@/features/settings/SettingsWindow";
import { cleanup, fireEvent, render, within } from "@solidjs/testing-library";
import { ThemeProvider } from "@/features/theme";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import defaults from "../../../../../src-tauri/crates/terax-state/src/settings/tests/fixtures/defaults.json";
import { PAGES, type PageId, SETTINGS, type SettingEntry } from "../catalog";

const bridge = vi.hoisted(() => ({
  read: (): unknown => undefined,
  listener: undefined as undefined | ((event: { payload: string }) => void),
  stop: vi.fn(),
}));
vi.mock("@/core/state", () => ({
  useTopic: (name: string) => ({
    get value() {
      return name === "settings" ? bridge.read() : undefined;
    },
  }),
}));
const quiet = vi.hoisted(
  () =>
    new Proxy(
      {},
      {
        get: (_target, name) =>
          name === "settingsKeyMasks" ||
          name === "ptyListShells" ||
          name === "wslListDistros"
            ? async () => []
            : name === "windowBackdropKind"
              ? async () => "vibrancy"
              : async () => null,
      },
    ),
);
vi.mock("@/core/commands", () => ({ commands: quiet }));
vi.mock("@/core/settingsBindings", () => ({ commands: quiet }));
vi.mock("@/core/platform", async (original) => ({
  ...(await original<typeof import("@/core/platform")>()),
  IS_MAC: true,
  IS_WINDOWS: true,
  USE_CUSTOM_WINDOW_CONTROLS: false,
}));
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  isTauri: () => true,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("@tauri-apps/api/app", () => ({
  getVersion: async () => "1.0.0",
  getName: async () => "Terax",
}));
vi.mock("@tauri-apps/plugin-os", () => ({
  platform: () => "macos",
  arch: () => "aarch64",
}));
vi.mock("@tauri-apps/plugin-autostart", () => ({
  isEnabled: async () => false,
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({
    listen: async (name: string, listener: typeof bridge.listener) => {
      expect(name).toBe("terax:settings-tab");
      bridge.listener = listener;
      return bridge.stop;
    },
  }),
}));
vi.mock("@/app/WindowControls", () => ({ WindowControls: () => null }));

const everything = {
  ...defaults,
  revision: 1,
  schemaVersion: 1,
  editorWordWrap: true,
  editorAutoSave: true,
  editorFormatOnSave: true,
  editorFormatter: "custom",
  autocompleteEnabled: true,
  sttProvider: "groq",
};

beforeEach(() => {
  bridge.read = () => everything;
  vi.stubGlobal("matchMedia", () =>
    Object.assign(new EventTarget(), { matches: true }),
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  window.history.replaceState(null, "", "/");
});

const open = () =>
  render(() => (
    <ThemeProvider>
      <SettingsWindow />
    </ThemeProvider>
  ));

const link = (page?: string) =>
  window.history.replaceState(
    null,
    "",
    `/settings.html${page ? `?tab=${page}` : ""}`,
  );

it("waits for the settings, follows old links and moves with the arrow keys", async () => {
  const [ready, setReady] = createSignal(false);
  bridge.read = () => (ready() ? everything : undefined);
  link("connections");
  const view = open();
  const tab = (name: string) => view.getByRole("tab", { name });
  expect(view.getByRole("status").textContent).toBe("Loading settings…");
  expect(tab("Models and keys").getAttribute("aria-selected")).toBe("true");
  setReady(true);
  flush();
  expect(
    await view.findByRole("heading", { name: "Models and keys" }),
  ).toBeTruthy();
  bridge.listener?.({ payload: "about" });
  flush();
  expect(await view.findByRole("heading", { name: "General" })).toBeTruthy();
  bridge.listener?.({ payload: "unknown" });
  flush();
  expect(tab("General").getAttribute("aria-selected")).toBe("true");
  fireEvent.keyDown(tab("Agents"), { key: "Home" });
  flush();
  expect(document.activeElement).toBe(tab("General"));
  fireEvent.keyDown(tab("General"), { key: "ArrowDown" });
  flush();
  expect(document.activeElement).toBe(tab("Terminal"));
  expect(await view.findByRole("heading", { name: "Terminal" })).toBeTruthy();
  view.unmount();
  await vi.waitFor(() => expect(bridge.stop).toHaveBeenCalledOnce());
});

it("says on Windows that workers do not run there", async () => {
  link("agents");
  const view = open();
  expect(await view.findByText("Workers require macOS or Linux.")).toBeTruthy();
  view.unmount();
});

it("opens on the search field, finds a row and goes to its control", async () => {
  link();
  const view = open();
  const field = view.getByRole("combobox", { name: "Search settings" });
  expect(await view.findByRole("heading", { name: "General" })).toBeTruthy();
  expect(view.getByRole("switch", { name: "Open at login" })).toBeTruthy();
  expect(view.getByRole("switch", { name: /Ask before closing/ })).toBeTruthy();
  expect(document.activeElement).toBe(field);
  fireEvent.input(field, { target: { value: "blinking" } });
  flush();
  const list = within(view.getByRole("listbox"));
  expect(list.getAllByRole("option")).toHaveLength(1);
  fireEvent.keyDown(field, { key: "Enter" });
  flush();
  const control = await view.findByRole("switch", { name: "Blinking cursor" });
  await vi.waitFor(() => expect(document.activeElement).toBe(control));
  expect((field as HTMLInputElement).value).toBe("");

  fireEvent.keyDown(document.body, { key: "/" });
  expect(document.activeElement).toBe(field);
  fireEvent.input(field, { target: { value: "new tab" } });
  flush();
  await view.findByRole("option", { name: /New tab/ });
  fireEvent.input(field, { target: { value: "zzzz" } });
  flush();
  expect(view.getByText(/Nothing found for "zzzz"/)).toBeTruthy();
  fireEvent.keyDown(field, { key: "Escape" });
  flush();
  expect(view.queryByText(/Nothing found/)).toBeNull();
});

it.each(Object.keys(PAGES) as PageId[])(
  "draws every catalogued row of %s",
  async (page) => {
    link(page);
    const view = open();
    await view.findByRole("heading", { level: 1, name: PAGES[page].label });
    const entries = Object.entries(SETTINGS) as [string, SettingEntry][];
    const expected = entries
      .filter(
        ([id, entry]) => entry.page === page && id !== "whispercppBaseURL",
      )
      .map(([id]) => id);
    await vi.waitFor(() => {
      const drawn = new Set(
        [...view.container.querySelectorAll("[data-setting]")].map((row) =>
          row.getAttribute("data-setting"),
        ),
      );
      expect(expected.filter((id) => !drawn.has(id))).toEqual([]);
    });
  },
);

it.each(["a new window", "an open one"])(
  "passes on that the usage card asks for the limits, to %s",
  (kind) => {
    link(kind === "a new window" ? "agents/limits" : undefined);
    const view = open();
    if (kind === "an open one") {
      expect(limitsAsked()).toBe(false);
      bridge.listener?.({ payload: "agents/limits" });
    }
    flush();
    expect(
      view.getByRole("tab", { name: "Agents" }).getAttribute("aria-selected"),
    ).toBe("true");
    expect(limitsAsked()).toBe(true);
    askLimits(false);
    flush();
  },
);
