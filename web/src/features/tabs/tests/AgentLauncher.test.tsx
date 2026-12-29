import { commands } from "@/core/commands";
import { AgentLauncher } from "@/features/tabs/AgentLauncher";
import { DEFAULT_AGENT_LAUNCH_COMMANDS } from "@/features/agents/lib/launcher";
import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@/core/commands", () => ({
  commands: {
    lspDetect: vi.fn(async (id: string) =>
      id === "codex" ? null : `/bin/${id}`,
    ),
    settingsUpdate: vi.fn().mockResolvedValue(null),
    workspaceCommand: vi.fn().mockResolvedValue(44),
  },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

it("uses the configured commands, prevents invalid input, saves edits, and creates the requested group", async () => {
  const stored = {
    ...DEFAULT_AGENT_LAUNCH_COMMANDS,
    codex: "codex --profile dev",
  };
  const onLaunched = vi.fn();
  const onBack = vi.fn();
  const ui = render(() => (
    <AgentLauncher
      spaceId="a"
      cwd="/work"
      commands={stored}
      onLaunched={onLaunched}
      onBack={onBack}
    />
  ));
  for (const name of ["Claude", "Codex", "Gemini", "Pi", "OpenCode", "Grok"]) {
    expect(ui.getByRole("button", { name })).toBeDefined();
  }
  expect(
    ui
      .getByRole("button", { name: "2 instances" })
      .getAttribute("aria-pressed"),
  ).toBe("true");
  fireEvent.click(ui.getByRole("button", { name: "Codex" }));
  fireEvent.click(ui.getByRole("button", { name: "4 instances" }));
  flush();
  const input = ui.getByRole("textbox", {
    name: "Start command",
  }) as HTMLInputElement;
  expect(input.value).toBe("codex --profile dev");
  fireEvent.input(input, { target: { value: " " } });
  flush();
  expect(
    (ui.getByRole("button", { name: "Launch 4 agents" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  expect(input.getAttribute("aria-invalid")).toBe("true");
  expect(commands.workspaceCommand).not.toHaveBeenCalled();

  fireEvent.input(input, { target: { value: " codex --profile local " } });
  flush();
  fireEvent.submit(input.form as HTMLFormElement);
  await waitFor(() => expect(onLaunched).toHaveBeenCalledOnce());
  expect(onLaunched).toHaveBeenCalledExactlyOnceWith(
    44,
    {
      agent: "codex",
      command: "codex --profile local",
      instances: 4,
    },
    "a",
  );
  expect(commands.settingsUpdate).toHaveBeenCalledExactlyOnceWith(
    {
      agentLaunchCommands: { ...stored, codex: "codex --profile local" },
    },
    null,
  );
  expect(commands.workspaceCommand).toHaveBeenCalledExactlyOnceWith({
    kind: "openTab",
    spaceId: "a",
    activate: true,
    tab: { kind: "agentGroup", title: "Codex × 4", instances: 4, cwd: "/work" },
  });
  fireEvent.click(ui.getByRole("button", { name: "Back to new tab menu" }));
  expect(onBack).toHaveBeenCalledOnce();
});

it("waits for Rust settings before enabling controls, and resets a custom command", async () => {
  const [prefs, setPrefs] =
    createSignal<typeof DEFAULT_AGENT_LAUNCH_COMMANDS>();
  const ui = render(() => (
    <AgentLauncher
      spaceId="a"
      commands={prefs()}
      onBack={vi.fn()}
      onLaunched={vi.fn()}
    />
  ));
  const input = ui.getByRole("textbox") as HTMLInputElement;
  expect(input.disabled).toBe(true);
  setPrefs({ ...DEFAULT_AGENT_LAUNCH_COMMANDS, claude: "my-claude" });
  flush();
  expect(input.disabled).toBe(false);
  expect(input.value).toBe("my-claude");
  fireEvent.click(ui.getByRole("button", { name: "Reset" }));
  flush();
  expect(input.value).toBe("claude");
  await waitFor(() =>
    expect(commands.settingsUpdate).toHaveBeenCalledExactlyOnceWith(
      {
        agentLaunchCommands: DEFAULT_AGENT_LAUNCH_COMMANDS,
      },
      null,
    ),
  );
});

it("says that an agent is not installed, unless it starts with an own command", async () => {
  const ui = render(() => (
    <AgentLauncher
      spaceId="a"
      commands={DEFAULT_AGENT_LAUNCH_COMMANDS}
      onLaunched={vi.fn()}
    />
  ));
  await waitFor(() => expect(commands.lspDetect).toHaveBeenCalledWith("codex"));
  expect(ui.queryByText(/was not found/)).toBeNull();
  fireEvent.click(ui.getByRole("button", { name: "Codex" }));
  expect(
    await ui.findByText("Codex was not found on this computer."),
  ).toBeDefined();
  fireEvent.input(ui.getByRole("textbox", { name: "Start command" }), {
    target: { value: "my-codex" },
  });
  flush();
  expect(ui.queryByText(/was not found/)).toBeNull();
});
