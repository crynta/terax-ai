import { commands, type Settings_Serialize } from "@/core/commands";
import { commands as editorCommands } from "@/core/editorBindings";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { emit } from "@tauri-apps/api/event";
import { LSP_SERVER_FOUND } from "@/core/lspPresets";
import { afterEach, expect, it, vi } from "vitest";
import defaults from "../../../../../src-tauri/crates/terax-state/src/settings/tests/fixtures/defaults.json";
import { EditorSection } from "../EditorSection";
import { SettingsProvider } from "../form";

const topic = vi.hoisted(() => ({
  read: () => ({}) as unknown as Settings_Serialize,
}));
vi.mock("@tauri-apps/api/event", () => ({ emit: vi.fn(async () => {}) }));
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
    settingsSetLspActivation: vi.fn(async () => null),
    lspDetect: vi.fn(
      async (target: Parameters<typeof commands.lspDetect>[0]) => {
        const command = typeof target === "string" ? target : target.recheck;
        return command === "rust-analyzer" ? "/opt/bin/rust-analyzer" : null;
      },
    ),
  },
}));
vi.mock("@/core/editorBindings", () => ({
  commands: {
    lspProbe: vi.fn(async (command: string) =>
      command === "rust-analyzer" ? "/opt/bin/rust-analyzer" : null,
    ),
  },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  vi.restoreAllMocks();
});

function mount(overrides: Partial<Settings_Serialize> = {}) {
  const [prefs, setPrefs] = createSignal({
    ...defaults,
    schemaVersion: 1,
    ...overrides,
  } as Settings_Serialize);
  topic.read = prefs;
  const view = render(() => (
    <SettingsProvider>
      <EditorSection />
    </SettingsProvider>
  ));
  return { view, setPrefs };
}

it("renders conditional editor controls and patches their settings", async () => {
  const { view, setPrefs } = mount();
  expect(view.queryByRole("spinbutton", { name: "Wrap at column" })).toBeNull();
  view.getByRole("switch", { name: "Wrap long lines" }).click();
  expect(commands.settingsUpdate).toHaveBeenLastCalledWith(
    { editorWordWrap: true },
    null,
  );

  setPrefs((previous) => ({
    ...previous,
    editorWordWrap: true,
    editorFormatOnSave: true,
    editorFormatterByLang: { py: "custom" },
  }));
  flush();
  expect(
    view.getByRole("textbox", { name: "Formatter command" }),
  ).toBeDefined();
  const column = view.getByRole<HTMLInputElement>("spinbutton", {
    name: "Wrap at column",
  });
  expect(column.value).toBe("80");
  column.focus();
  fireEvent.input(column, { target: { value: "1000" } });
  column.blur();
  expect(commands.settingsUpdate).toHaveBeenLastCalledWith(
    { editorWordWrapColumn: 500 },
    null,
  );

  fireEvent.keyDown(view.getByRole("button", { name: /Formatter for py/ }), {
    key: "Enter",
  });
  await vi.dynamicImportSettled();
  fireEvent.click(await screen.findByRole("option", { name: "Ruff" }));
  expect(commands.settingsUpdate).toHaveBeenLastCalledWith(
    { editorFormatterByLang: { py: "ruff" } },
    null,
  );
});

it("activates detected servers and saves custom servers and activation together", async () => {
  const { view } = mount();
  // A prior settings visit can leave a different executable in the cache.
  view.getByRole("button", { name: "Detect Rust again" }).click();
  flush();
  await view.findByText("rust-analyzer, installed");
  view.getByRole("switch", { name: "Enable Rust language server" }).click();
  expect(commands.settingsSetLspActivation).toHaveBeenCalledWith(
    "rust-analyzer",
    "enabled",
  );

  view.getByRole("button", { name: "Add a server" }).click();
  flush();
  await vi.dynamicImportSettled();
  const dialog = within(
    await screen.findByRole("dialog", { name: "Custom language server" }),
  );
  fireEvent.input(dialog.getByRole("textbox", { name: "Name" }), {
    target: { value: "Example" },
  });
  fireEvent.input(dialog.getByRole("textbox", { name: "Command" }), {
    target: { value: "example-ls" },
  });
  fireEvent.input(dialog.getByRole("textbox", { name: "File extensions" }), {
    target: { value: ".Foo, bar" },
  });
  flush();
  vi.mocked(commands.settingsUpdate).mockRejectedValueOnce({
    lspCustomServers: "Custom language server rejected",
  });
  dialog.getByRole("button", { name: "Add server" }).click();
  expect((await dialog.findByRole("alert")).textContent).toContain(
    "Custom language server rejected",
  );
  dialog.getByRole("button", { name: "Add server" }).click();
  expect(commands.settingsUpdate).toHaveBeenLastCalledWith(
    {
      lspActivation: { "custom-example-ls": "enabled" },
      lspCustomServers: [
        {
          id: "custom-example-ls",
          name: "Example",
          command: "example-ls",
          args: [],
          languages: { foo: "foo", bar: "foo" },
          rootMarkers: [],
        },
      ],
    },
    null,
  );
});

it("offers installation for an undetected preset and enables it when rediscovered", async () => {
  const { view } = mount();
  await view.findByText("typescript-language-server, not installed");
  view
    .getByRole("switch", { name: "Enable TypeScript language server" })
    .click();
  await vi.dynamicImportSettled();
  const dialog = within(
    await screen.findByRole("dialog", {
      name: "Install TypeScript language server",
    }),
  );
  expect(
    dialog.getByText("npm install -g typescript-language-server typescript"),
  ).toBeDefined();
  dialog.getByRole("button", { name: "Check again" }).click();
  await dialog.findByText(/Still not found/);
  expect(commands.lspDetect).toHaveBeenLastCalledWith({
    recheck: "typescript-language-server",
  });

  vi.mocked(commands.lspDetect).mockResolvedValueOnce(
    "/opt/bin/typescript-language-server",
  );
  dialog.getByRole("button", { name: "Check again" }).click();
  await vi.waitFor(() =>
    expect(commands.settingsSetLspActivation).toHaveBeenCalledExactlyOnceWith(
      "typescript",
      "enabled",
    ),
  );
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("reuses detection across visits and ignores an older detection after a fresh check", async () => {
  const warn = vi.spyOn(console, "warn");
  const { view } = mount();
  await view.findByText("rust-analyzer, installed");
  view.unmount();
  vi.mocked(editorCommands.lspProbe).mockClear();

  const next = mount({ lspActivation: { "rust-analyzer": "enabled" } }).view;
  expect(next.getByText("rust-analyzer, installed")).toBeTruthy();
  expect(editorCommands.lspProbe).not.toHaveBeenCalled();
  let finishOld!: (result: string) => void;
  vi.mocked(commands.lspDetect)
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishOld = resolve;
        }),
    )
    .mockResolvedValueOnce("/new/rust-analyzer");
  const check = next.getByRole("button", { name: "Detect Rust again" });
  check.click();
  check.click();
  expect(commands.lspDetect).toHaveBeenCalledTimes(2);
  await next.findByTitle("/new/rust-analyzer");
  finishOld("/old/rust-analyzer");
  await vi.waitFor(() =>
    expect(vi.mocked(commands.lspDetect).mock.settledResults[0].type).toBe(
      "fulfilled",
    ),
  );
  flush();
  expect(next.getByTitle("/new/rust-analyzer")).toBeTruthy();
  expect(emit).toHaveBeenCalledExactlyOnceWith(
    LSP_SERVER_FOUND,
    "rust-analyzer",
  );
  expect(warn.mock.calls.flat().map(String).join(" ")).not.toMatch(
    /STRICT_READ_UNTRACKED|untracked reactive read/i,
  );
});
