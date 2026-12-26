import { commands, type SettingsSnapshot_Serialize } from "@/core/commands";
import { toast } from "@/ui/toast";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { enable } from "@tauri-apps/plugin-autostart";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import defaults from "../../../../../src-tauri/crates/terax-state/src/settings/tests/fixtures/defaults.json";
import { SettingsProvider } from "../form";
import { GeneralSection } from "../GeneralSection";
import { TerminalSection } from "../TerminalSection";

vi.mock("@/ui/toast", () => ({ toast: { error: vi.fn() } }));

const topic = vi.hoisted(() => ({
  read: () => ({}) as unknown as SettingsSnapshot_Serialize,
}));
vi.mock("@/core/state", () => ({
  useTopic: (name: string) => ({
    get value() {
      return name === "settings" ? topic.read() : undefined;
    },
  }),
}));
vi.mock("@/core/commands", () => ({
  commands: {
    settingsUpdate: vi.fn(async () => 1),
    ptyListShells: vi.fn(async () => [
      { name: "Fish", path: "/opt/bin/fish", integrated: true },
      { name: "Nu", path: "/opt/bin/nu", integrated: false },
    ]),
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

const snapshot = (overrides = {}) =>
  ({
    ...defaults,
    revision: 0,
    schemaVersion: 1,
    ...overrides,
  }) as SettingsSnapshot_Serialize;

const terminal = () =>
  render(() => (
    <SettingsProvider>
      <TerminalSection />
    </SettingsProvider>
  ));

it("shows stored terminal values and says what a bare shell cannot do", async () => {
  const [prefs, setPrefs] = createSignal(
    snapshot({ terminalShell: "/opt/bin/fish", terminalScrollSpeed: 1.2 }),
  );
  topic.read = prefs;
  const view = terminal();
  const shell = view.getByRole("button", { name: /^Shell/ });
  await vi.waitFor(() => expect(shell.textContent).toBe("Fish"));
  expect(view.getByRole("button", { name: /Scroll speed/ }).textContent).toBe(
    "1.2x",
  );
  fireEvent.keyDown(shell, { key: "Enter" });
  await vi.dynamicImportSettled();
  fireEvent.click(await screen.findByRole("option", { name: "Automatic" }));
  await vi.waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
  expect(commands.settingsUpdate).toHaveBeenLastCalledWith(
    { terminalShell: "" },
    null,
  );
  setPrefs((previous) => ({ ...previous, terminalShell: "/opt/bin/nu" }));
  flush();
  expect(view.getByText(/cannot follow folders/)).toBeTruthy();
});

it("commits a trimmed font on blur and shows the refusal beside the row", async () => {
  topic.read = () => snapshot();
  vi.mocked(commands.settingsUpdate).mockRejectedValueOnce({
    terminalFontFamily: "Invalid font family",
  });
  const view = terminal();
  const font = view.getByRole<HTMLInputElement>("textbox", { name: "Font" });
  font.focus();
  fireEvent.input(font, { target: { value: "  Example Mono " } });
  expect(commands.settingsUpdate).not.toHaveBeenCalled();
  font.blur();
  expect(commands.settingsUpdate).toHaveBeenCalledExactlyOnceWith(
    { terminalFontFamily: "Example Mono" },
    null,
  );
  const alert = await view.findByRole("alert");
  expect(alert.textContent).toBe("Invalid font family");
  expect(alert.closest("[data-setting]")?.getAttribute("data-setting")).toBe(
    "terminalFontFamily",
  );
  expect(toast.error).not.toHaveBeenCalled();
  expect(font.value).toBe("");

  fireEvent.input(font, { target: { value: "Good Mono" } });
  fireEvent.blur(font);
  await vi.waitFor(() => expect(view.queryByRole("alert")).toBeNull());
});

it("keeps the selection while saving and restores it if Rust rejects the change", async () => {
  topic.read = () => snapshot();
  let reject!: (error: Error) => void;
  vi.mocked(commands.settingsUpdate).mockImplementationOnce(
    () =>
      new Promise((_resolve, fail) => {
        reject = fail;
      }),
  );
  const view = terminal();
  const select = view.getByRole("button", { name: /Drawing/ });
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

it("says beside the switch why opening at login failed", async () => {
  topic.read = () => snapshot();
  vi.mocked(enable).mockRejectedValueOnce("Not allowed by the system");
  const view = render(() => (
    <SettingsProvider>
      <GeneralSection />
    </SettingsProvider>
  ));
  fireEvent.click(view.getByRole("switch", { name: "Open at login" }));
  expect((await view.findByRole("alert")).textContent).toBe(
    "Not allowed by the system",
  );
  expect(commands.settingsUpdate).not.toHaveBeenCalled();
});
