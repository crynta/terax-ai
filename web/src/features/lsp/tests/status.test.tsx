import { commands as editorCommands } from "@/core/editorBindings";
import { commands, type Settings_Serialize } from "@/core/commands";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { toast } from "@/ui/toast";
import defaults from "../../../../../src-tauri/crates/terax-state/src/settings/tests/fixtures/defaults.json";
import { LspProvider, useLspRuntime } from "../editorLsp";
import { createLspSessionController } from "../sessionController";
import { LspStatusPill } from "../LspStatusPill";

vi.mock("../sessionController", { spy: true });
vi.mock("@/core/editorBindings", () => ({ commands: { lspProbe: vi.fn() } }));
vi.mock("@/core/commands", () => ({
  commands: {
    settingsSetLspActivation: vi.fn().mockResolvedValue(null),
  },
}));

afterEach(() => {
  cleanup();
  vi.mocked(editorCommands.lspProbe).mockReset();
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

function mountRuntime() {
  let runtime!: NonNullable<ReturnType<typeof useLspRuntime>>;
  function Capture() {
    const value = useLspRuntime();
    if (!value) throw new Error("Missing LSP provider");
    runtime = value;
    return null;
  }
  const settings = {
    ...defaults,
    schemaVersion: 1,
    lspActivation: { typescript: "enabled" },
  } as Settings_Serialize;
  render(() => (
    <LspProvider native settings={settings} environment={{ kind: "local" }}>
      <Capture />
      <LspStatusPill filePath="/project/main.ts" />
    </LspProvider>
  ));
  flush();
  return runtime;
}

it("shares ongoing probes and caches both missing and detected servers until a recheck", async () => {
  const { detect } = mountRuntime();
  const probe = vi
    .mocked(editorCommands.lspProbe)
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce("/bin/gopls");
  expect(await Promise.all([detect("gopls"), detect("gopls")])).toEqual([
    null,
    null,
  ]);
  flush();
  await expect(detect("gopls")).resolves.toBeNull();
  expect(probe).toHaveBeenCalledOnce();
  await expect(detect("gopls", true)).resolves.toBe("/bin/gopls");
  flush();
  await expect(detect("gopls")).resolves.toBe("/bin/gopls");
  expect(probe.mock.calls).toEqual([
    ["gopls", false],
    ["gopls", true],
  ]);
});

it("updates the active session without requesting a restart during quiet cleanup", async () => {
  const { load, status } = mountRuntime();
  const service = await load();
  expect(await load()).toBe(service);
  expect(createLspSessionController).toHaveBeenCalledOnce();
  const [{ runtime }] = vi.mocked(createLspSessionController).mock.calls[0];
  const session = {
    key: "typescript\u0000/project",
    presetId: "typescript",
    root: "/project",
  };
  runtime.upsertSession({ ...session, status: "starting" });
  flush();
  expect(screen.getByTitle("Language server starting")).toBeTruthy();
  runtime.upsertSession({ ...session, status: "running" });
  flush();
  expect(screen.getByTitle("Language server active")).toBeTruthy();
  expect(Object.keys(status.sessions)).toEqual([session.key]);
  runtime.removeSessionQuiet(session.key);
  flush();
  expect(screen.queryByTitle("Language server active")).toBeNull();
  expect(status.generations.typescript).toBeUndefined();
  runtime.upsertSession({ ...session, status: "running" });
  runtime.removeSession(session.key, session.presetId);
  flush();
  expect(status.sessions[session.key]).toBeUndefined();
  expect(status.generations.typescript).toBe(1);
});

it("clears only the restarted server's failure and advances its generation", async () => {
  const { load, status } = mountRuntime();
  const service = await load();
  const [{ runtime }] = vi.mocked(createLspSessionController).mock.calls[0];
  runtime.setFailed("typescript", "Server exited");
  runtime.setFailed("rust-analyzer", "Other session");
  runtime.bumpGeneration("rust-analyzer");
  runtime.bumpGeneration("typescript");
  flush();
  expect(screen.getByTitle("Language server stopped")).toBeTruthy();
  await service.restartPresetSessions("typescript");
  flush();
  expect(screen.queryByTitle("Language server stopped")).toBeNull();
  expect(status.failures.typescript).toBeUndefined();
  expect(status.failures["rust-analyzer"]).toBe("Other session");
  expect(status.generations.typescript).toBe(2);
  expect(status.generations["rust-analyzer"]).toBe(1);
});
