import { toast } from "@/ui/toast";
import { commands, type SettingsSnapshot_Serialize } from "@/core/commands";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import defaults from "../../../../../src-tauri/crates/terax-state/src/settings/tests/fixtures/defaults.json";
import { SettingsProvider } from "../form";
import { GeneralSection } from "../GeneralSection";

vi.mock("@/ui/toast", () => ({ toast: { error: vi.fn() } }));

const topic = vi.hoisted(() => ({
  read: () => ({}) as unknown as SettingsSnapshot_Serialize,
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
    settingsUpdate: vi.fn(async () => 1),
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
    revision: 0,
    schemaVersion: 1,
    terminalShell: "/opt/bin/fish",
    defaultWorkspaceEnv: "wsl:Ubuntu",
    terminalScrollSpeed: 1.2,
  } as SettingsSnapshot_Serialize);
  topic.read = prefs;
  const view = render(() => (
    <SettingsProvider>
      <GeneralSection />
    </SettingsProvider>
  ));
  const shell = view.getByRole("button", { name: /Integrated terminal shell/ });
  const environment = view.getByRole("button", {
    name: /Workspace environment/,
  });
  await vi.waitFor(() => {
    expect(shell.textContent).toBe("Fish");
    expect(environment.textContent).toBe("Ubuntu (unavailable)");
  });
  expect(view.getByRole("button", { name: /Scroll speed/ }).textContent).toBe(
    "1.2x",
  );

  fireEvent.keyDown(shell, { key: "Enter" });
  await vi.dynamicImportSettled();
  fireEvent.click(await screen.findByRole("option", { name: "Auto" }));
  await vi.waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
  expect(commands.settingsUpdate).toHaveBeenLastCalledWith(
    { terminalShell: "" },
    null,
  );
  fireEvent.keyDown(environment, { key: "Enter" });
  fireEvent.click(await screen.findByRole("option", { name: "WSL: Debian" }));
  await vi.waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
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
  flush();
  expect(view.getByText("125%")).toBeTruthy();
  setPrefs((previous) => ({ ...previous, zoomLevel: 1.3, revision: 2 }));
  await vi.waitFor(() => expect(view.getByText("130%")).toBeTruthy());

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
  topic.read = () =>
    ({ ...defaults, revision: 0, schemaVersion: 1 }) as SettingsSnapshot_Serialize;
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

it("keeps the selection while saving and restores it if Rust rejects the change", async () => {
  topic.read = () =>
    ({ ...defaults, revision: 0, schemaVersion: 1 }) as SettingsSnapshot_Serialize;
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
  const select = view.getByRole("button", { name: /Terminal renderer/ });
  expect(select.textContent).toBe("Automatic");
  fireEvent.keyDown(select, { key: "Enter" });
  await vi.dynamicImportSettled();
  fireEvent.click(await screen.findByRole("option", { name: "WebGL" }));
  await vi.waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
  flush();
  expect(select.textContent).toBe("WebGL");
  reject(new Error("Could not save renderer"));
  await vi.waitFor(() => expect(select.textContent).toBe("Automatic"));
});
