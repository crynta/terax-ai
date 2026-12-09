import { toast } from "@/ui/toast";
import { commands, type Settings_Serialize } from "@/core/commands";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import defaults from "../../../../../src-tauri/crates/terax-state/src/settings/tests/fixtures/defaults.json";
import { SettingsProvider } from "../form";
import { GeneralSection } from "../GeneralSection";

vi.mock("@/ui/toast", () => ({ toast: { error: vi.fn() } }));

const topic = vi.hoisted(() => ({
  read: () => ({}) as unknown as Settings_Serialize,
}));
vi.mock("@/core/state", () => ({
  useTopic: (name: string) => {
    expect(name).toBe("settings");
    return {
      get value() {
        return topic.read();
      },
    };
  },
}));
vi.mock("@/core/commands", () => ({
  commands: {
    settingsUpdate: vi.fn(async () => null),
    ptyListShells: vi.fn(async () => [
      { name: "Fish", path: "/opt/bin/fish", integrated: true },
    ]),
    wslListDistros: vi.fn(async () => [{ name: "Debian" }]),
  },
}));
vi.mock("@tauri-apps/plugin-autostart", () => ({
  isEnabled: vi.fn(async () => false),
  enable: vi.fn(async () => {}),
  disable: vi.fn(async () => {}),
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

it("renders settings from the topic and sends typed patches for terminal and appearance changes", async () => {
  const [prefs, setPrefs] = createSignal({
    ...defaults,
    schemaVersion: 1,
    terminalShell: "/opt/bin/fish",
    defaultWorkspaceEnv: "wsl:Ubuntu",
    terminalScrollSpeed: 1.2,
  } as Settings_Serialize);
  topic.read = prefs;
  const view = render(() => (
    <SettingsProvider>
      <GeneralSection />
    </SettingsProvider>
  ));
  const fish = await view.findByRole("option", {
    name: "Fish",
    selected: true,
  });
  expect(fish).toBeDefined();
  expect(
    view.getByRole("option", { name: "Ubuntu (unavailable)", selected: true }),
  ).toBeDefined();
  expect(
    view.getByRole("option", { name: "1.2x", selected: true }),
  ).toBeDefined();

  fireEvent.change(
    view.getByRole("combobox", { name: "Integrated terminal shell" }),
    { target: { value: "" } },
  );
  expect(commands.settingsUpdate).toHaveBeenLastCalledWith(
    { terminalShell: "" },
    null,
  );
  fireEvent.change(
    view.getByRole("combobox", { name: "Workspace environment" }),
    { target: { value: "wsl:Debian" } },
  );
  expect(commands.settingsUpdate).toHaveBeenLastCalledWith(
    { defaultWorkspaceEnv: "wsl:Debian" },
    null,
  );

  fireEvent.input(view.getByRole("slider", { name: "UI zoom level" }), {
    target: { value: "1.25" },
  });
  expect(commands.settingsUpdate).toHaveBeenLastCalledWith(
    { zoomLevel: 1.25 },
    null,
  );
  setPrefs((previous) => ({ ...previous, zoomLevel: 1.25 }));
  flush();
  expect(view.getByText("125%")).toBeDefined();

  const dark = view.getByRole("button", { name: "Dark" });
  dark.click();
  expect(commands.settingsUpdate).toHaveBeenLastCalledWith(
    { theme: "dark" },
    null,
  );
  expect(dark.getAttribute("aria-pressed")).toBe("false");
  setPrefs((previous) => ({ ...previous, theme: "dark" }));
  flush();
  expect(dark.getAttribute("aria-pressed")).toBe("true");
});

it("commits a trimmed terminal font on blur and displays a rejected Rust patch", async () => {
  topic.read = () => ({ ...defaults, schemaVersion: 1 }) as Settings_Serialize;
  vi.mocked(commands.settingsUpdate).mockRejectedValueOnce({
    terminalFontFamily: "Invalid font family",
  });
  const view = render(() => (
    <SettingsProvider>
      <GeneralSection />
    </SettingsProvider>
  ));
  const font = view.getByRole<HTMLInputElement>("textbox", {
    name: "Font family",
  });
  font.focus();
  fireEvent.input(font, { target: { value: "  Example Mono " } });
  expect(commands.settingsUpdate).not.toHaveBeenCalled();
  font.blur();
  expect(commands.settingsUpdate).toHaveBeenCalledExactlyOnceWith(
    { terminalFontFamily: "Example Mono" },
    null,
  );
  await vi.waitFor(() =>
    expect(toast.error).toHaveBeenCalledWith(
      "terminalFontFamily: Invalid font family",
    ),
  );
  expect(font.value).toBe("");
});

it("keeps the native selection while saving and restores it if Rust rejects the change", async () => {
  topic.read = () => ({ ...defaults, schemaVersion: 1 }) as Settings_Serialize;
  let reject!: (error: Error) => void;
  vi.mocked(commands.settingsUpdate).mockImplementationOnce(
    () =>
      new Promise((_resolve, fail) => {
        reject = fail;
      }),
  );
  const view = render(() => (
    <SettingsProvider>
      <GeneralSection />
    </SettingsProvider>
  ));
  const select = view.getByRole<HTMLSelectElement>("combobox", {
    name: "Terminal renderer",
  });
  expect(select.value).toBe("auto");
  fireEvent.change(select, { target: { value: "webgl" } });
  flush();
  expect(select.value).toBe("webgl");
  reject(new Error("Could not save renderer"));
  await vi.waitFor(() => expect(select.value).toBe("auto"));
});
