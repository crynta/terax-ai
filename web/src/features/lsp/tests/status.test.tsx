import { commands as editorCommands } from "@/core/editorBindings";
import { commands, type Settings_Serialize } from "@/core/commands";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { toast } from "@/ui/toast";
import { LspProvider } from "../editorLsp";
import { LspStatusPill } from "../LspStatusPill";

vi.mock("@/core/editorBindings", () => ({ commands: { lspProbe: vi.fn() } }));
vi.mock("@/core/commands", () => ({
  commands: {
    settingsSetLspActivation: vi.fn().mockResolvedValue(null),
  },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

it("offers to enable a detected server through typed settings IPC", async () => {
  vi.mocked(editorCommands.lspProbe).mockResolvedValue(
    "/bin/typescript-language-server",
  );
  const ui = render(() => (
    <LspProvider native environment={{ kind: "local" }}>
      <LspStatusPill filePath="/project/main.ts" />
    </LspProvider>
  ));
  fireEvent.click(
    await ui.findByRole("button", { name: "Enable TypeScript LSP" }),
  );
  expect(editorCommands.lspProbe).toHaveBeenCalledExactlyOnceWith(
    "typescript-language-server",
    false,
  );
  expect(commands.settingsSetLspActivation).toHaveBeenCalledExactlyOnceWith(
    "typescript",
    "enabled",
  );
});

it("rechecks a missing server from the install menu", async () => {
  vi.mocked(editorCommands.lspProbe)
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce("/bin/typescript-language-server");
  const ui = render(() => (
    <LspProvider native environment={{ kind: "local" }}>
      <LspStatusPill filePath="/project/main.ts" />
    </LspProvider>
  ));
  fireEvent.click(
    await ui.findByRole("button", { name: "Install TypeScript LSP" }),
  );
  flush();
  fireEvent.click(await screen.findByRole("button", { name: "Check again" }));
  expect(
    await ui.findByRole("button", { name: "Enable TypeScript LSP" }),
  ).toBeDefined();
  expect(editorCommands.lspProbe).toHaveBeenCalledTimes(2);
});

it("re-probes a missing server when the configured shell changes", async () => {
  vi.mocked(editorCommands.lspProbe)
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce("/bin/typescript-language-server");
  const [settings, setSettings] = createSignal({
    lspActivation: {},
    lspCustomServers: [],
    terminalShell: "",
  } as unknown as Settings_Serialize);
  const ui = render(() => (
    <LspProvider native settings={settings()} environment={{ kind: "local" }}>
      <LspStatusPill filePath="/project/main.ts" />
    </LspProvider>
  ));
  await ui.findByRole("button", { name: "Install TypeScript LSP" });
  expect(editorCommands.lspProbe).toHaveBeenCalledTimes(1);

  setSettings({ ...settings(), terminalShell: "/usr/bin/fish" });
  flush();
  expect(
    await ui.findByRole("button", { name: "Enable TypeScript LSP" }),
  ).toBeDefined();
  expect(editorCommands.lspProbe).toHaveBeenCalledTimes(2);
  expect(editorCommands.lspProbe).toHaveBeenLastCalledWith(
    "typescript-language-server",
    false,
  );
});

it("discards probe results from the previous shell", async () => {
  let resolveOld: (value: string | null) => void = () => {};
  vi.mocked(editorCommands.lspProbe)
    .mockImplementationOnce(
      () => new Promise((resolve) => (resolveOld = resolve)),
    )
    .mockResolvedValueOnce("/bin/typescript-language-server");
  const [settings, setSettings] = createSignal({
    lspActivation: {},
    lspCustomServers: [],
    terminalShell: "",
  } as unknown as Settings_Serialize);
  const ui = render(() => (
    <LspProvider native settings={settings()} environment={{ kind: "local" }}>
      <LspStatusPill filePath="/project/main.ts" />
    </LspProvider>
  ));
  await vi.waitFor(() =>
    expect(editorCommands.lspProbe).toHaveBeenCalledTimes(1),
  );

  setSettings({ ...settings(), terminalShell: "/usr/bin/fish" });
  flush();
  expect(
    await ui.findByRole("button", { name: "Enable TypeScript LSP" }),
  ).toBeDefined();
  expect(editorCommands.lspProbe).toHaveBeenCalledTimes(2);
  resolveOld(null);
  // Let the stale probe's .catch().then() continuations finish before checking.
  await new Promise((resolve) => setTimeout(resolve, 0));
  flush();
  expect(
    await ui.findByRole("button", { name: "Enable TypeScript LSP" }),
  ).toBeDefined();
});

it("keeps the local language server controls out of WSL workspaces", () => {
  const ui = render(() => (
    <LspProvider native environment={{ kind: "wsl", distro: "Ubuntu" }}>
      <LspStatusPill filePath="/project/main.ts" />
    </LspProvider>
  ));
  flush();
  expect(ui.queryByRole("button")).toBeNull();
  expect(editorCommands.lspProbe).not.toHaveBeenCalled();
});

it("reports a rejected recheck and lets the user retry", async () => {
  const probe = vi
    .mocked(editorCommands.lspProbe)
    .mockResolvedValueOnce(null)
    .mockRejectedValueOnce(new Error("Server check failed"))
    .mockResolvedValueOnce("/bin/typescript-language-server");
  const report = vi.spyOn(toast, "error").mockImplementation(() => "");
  try {
    const ui = render(() => (
      <LspProvider native environment={{ kind: "local" }}>
        <LspStatusPill filePath="/project/main.ts" />
      </LspProvider>
    ));
    const install = await ui.findByRole("button", {
      name: "Install TypeScript LSP",
    });
    fireEvent.click(install);
    fireEvent.click(await screen.findByRole("button", { name: "Check again" }));
    await vi.waitFor(() =>
      expect(report).toHaveBeenCalledWith(
        "Could not check language server",
        expect.objectContaining({ description: "Error: Server check failed" }),
      ),
    );
    const retry = await screen.findByRole<HTMLButtonElement>("button", {
      name: "Check again",
    });
    expect(retry.disabled).toBe(false);
    fireEvent.click(retry);
    expect(
      await ui.findByRole("button", { name: "Enable TypeScript LSP" }),
    ).toBeTruthy();
    expect(probe).toHaveBeenCalledTimes(3);
    expect(probe).toHaveBeenLastCalledWith("typescript-language-server", true);
  } finally {
    report.mockRestore();
  }
});
