import { commands as editorCommands } from "@/core/editorBindings";
import { commands } from "@/core/commands";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import { toast } from "@/ui/toast";
import { LspProvider } from "../editorLsp";
import { LspStatusPill } from "../LspStatusPill";

vi.mock("@/core/editorBindings", () => ({ commands: { lspProbe: vi.fn() } }));
vi.mock("@/core/commands", () => ({
  commands: {
    settingsSetLspActivation: vi.fn().mockResolvedValue(null),
  },
}));

beforeAll(() => import("@/ui/AnchoredPopover"));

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
