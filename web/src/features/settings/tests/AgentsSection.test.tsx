import { commands, type SettingsSnapshot_Serialize } from "@/core/commands";
import {
  commands as engine,
  type OpenSession_Serialize,
  type Preview_Serialize,
  type SetupState,
} from "@/core/settingsBindings";
import {
  cleanup,
  fireEvent,
  render,
  waitFor,
  within,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { beforeEach, expect, it, vi } from "vitest";
import defaults from "../../../../../src-tauri/crates/terax-state/src/settings/tests/fixtures/defaults.json";
import { AgentsSection } from "../AgentsSection";
import { BellStates } from "../agents/BellStates";
import { SettingsProvider } from "../form";
import { askLimits, limitsAsked } from "../navigation";

const topics = vi.hoisted(() => ({
  read: (_name: string): unknown => undefined,
}));
vi.mock("@/core/state", () => ({
  useTopic: (name: string) => ({
    get value() {
      return topics.read(name);
    },
  }),
}));
vi.mock("@/core/commands", () => ({
  commands: {
    settingsUpdate: vi.fn(async () => 1),
    lspDetect: vi.fn(),
    agentHooksStatus: vi.fn(),
    agentEnableHooks: vi.fn(async () => null),
    agentDisableHooks: vi.fn(async () => null),
    openSettingsWindow: vi.fn(async () => null),
  },
}));
const events = vi.hoisted(() => ({ listen: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => events);
const main = vi.hoisted(() => ({ setFocus: vi.fn(async () => {}) }));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  WebviewWindow: { getByLabel: vi.fn(async () => main) },
}));
vi.mock("@/core/settingsBindings", () => ({
  commands: {
    settingsAgentSetup: vi.fn(),
    settingsClaudeStatusLine: vi.fn(),
  },
}));

const files = [
  { path: "/home/me/.claude/settings.json", edits: ["+ terax hooks"] },
];
const report = (
  state: SetupState,
  extra: Partial<Preview_Serialize> = {},
  sessions: OpenSession_Serialize[] = [],
): Preview_Serialize => ({
  installed: ["setUp", "needsSession", "changed"].includes(state),
  coordination: true,
  revision: "r1",
  replacements: 0,
  limits: "none",
  files: ["ready", "needsUpdate", "changed"].includes(state) ? files : [],
  status: {
    state,
    reason: "",
    action: "",
    canApply: !["notInstalled", "tooOld", "unavailable"].includes(state),
    sessions,
  },
  ...extra,
});
const setup = vi.mocked(engine.settingsAgentSetup);
const statusLine = vi.mocked(engine.settingsClaudeStatusLine);

beforeEach(() => {
  cleanup();
  vi.clearAllMocks();
  const [snapshot] = createSignal({
    ...defaults,
    revision: 1,
    schemaVersion: 1,
  } as unknown as SettingsSnapshot_Serialize);
  topics.read = (name) => (name === "settings" ? snapshot() : undefined);
  events.listen.mockResolvedValue(() => {});
  vi.mocked(commands.lspDetect).mockResolvedValue(null);
  vi.mocked(commands.agentHooksStatus).mockResolvedValue(false);
  setup.mockReset();
  setup.mockResolvedValue(report("notInstalled"));
  statusLine.mockReset();
  statusLine.mockResolvedValue("off");
});

const open = () =>
  render(() => (
    <SettingsProvider>
      <AgentsSection />
    </SettingsProvider>
  ));
const row = (view: ReturnType<typeof open>, name: string) =>
  within(
    view
      .getByRole("heading", { name })
      .closest("[data-setting]") as HTMLElement,
  );

it("helps on a computer without any agent", async () => {
  const view = open();
  await view.findAllByText("Not installed");
  const claude = row(view, "Claude Code");
  expect(claude.getByRole("status").textContent).toBe("Not installed");
  fireEvent.click(claude.getByRole("button", { name: "Install" }));
  flush();
  expect(document.activeElement).toBe(
    claude.getByRole("button", { name: "Claude Code details" }),
  );
  expect(claude.getByText(/claude\.ai\/install/)).toBeTruthy();
  expect(
    view.getByText("Not installed: Gemini, Pi, OpenCode, Grok."),
  ).toBeTruthy();
  setup.mockResolvedValue(report("ready"));
  fireEvent.click(claude.getByRole("button", { name: "Check again" }));
  await claude.findByRole("button", { name: "Set up" });
});

it("shows the changes first, applies them, and names the sessions to restart", async () => {
  setup.mockResolvedValue(report("needsUpdate", { replacements: 3 }));
  const view = open();
  const claude = row(view, "Claude Code");
  fireEvent.click(await claude.findByRole("button", { name: "Review" }));
  const review = within(
    await claude.findByRole("region", { name: /Review the changes/ }),
  );
  expect(review.getByText("Replaces 3 older Terax hooks.")).toBeTruthy();
  expect(review.queryByText(/review hooks/)).toBeNull();
  expect(review.getByText("/home/me/.claude/settings.json")).toBeTruthy();
  expect(setup).not.toHaveBeenCalledWith("claude", false, "r1");

  setup.mockRejectedValueOnce("Claude is saving. Retry shortly.");
  fireEvent.click(review.getByRole("button", { name: "Apply" }));
  expect((await review.findByRole("alert")).textContent).toBe(
    "Claude is saving. Retry shortly.",
  );

  setup.mockResolvedValue(
    report("needsSession", {}, [
      {
        ptyId: 7,
        tabId: 4,
        title: "Fix the tests",
        cwd: "/code/harbor",
        command: "claude --resume 12345678",
        exact: true,
      },
      {
        ptyId: 8,
        tabId: null,
        title: "Docs",
        cwd: null,
        command: "claude --resume",
        exact: false,
      },
    ]),
  );
  fireEvent.click(review.getByRole("button", { name: "Apply" }));
  await waitFor(() =>
    expect(claude.getByRole("status").textContent).toBe(
      "2 open sessions need a restart",
    ),
  );
  expect(claude.getByText(/exit.*background/i)).toBeTruthy();

  expect(setup).toHaveBeenCalledWith("claude", false, "r1");
  expect(claude.getByText("claude --resume 12345678")).toBeTruthy();
  expect(claude.getAllByText(/Choose this session/)).toHaveLength(1);
  expect(document.activeElement).toBe(
    claude.getByRole("button", { name: "Claude Code details" }),
  );
});

it("tells a background session to stop first, without the advice for tabs", async () => {
  setup.mockResolvedValue(
    report("needsSession", {}, [
      {
        ptyId: null,
        tabId: null,
        title: "Synthetic",
        cwd: "/fixture",
        command:
          "claude stop 16916916 && claude --resume 16916916-9169-4169-8169-169169169169",
        exact: true,
      },
    ]),
  );
  const view = open();
  const claude = row(view, "Claude Code");
  await waitFor(() =>
    expect(claude.getByRole("status").textContent).toBe(
      "One open session needs a restart",
    ),
  );
  fireEvent.click(claude.getByRole("button", { name: "Restart steps" }));
  flush();
  expect(claude.getByText(/Runs in the background/)).toBeTruthy();
  expect(claude.getByText(/claude stop 16916916/)).toBeTruthy();
  expect(claude.queryByText(/exit.*background/i)).toBeNull();
});

it.each([true, false])(
  "explains Codex hook trust before Apply and separates tool discovery (coordination %s)",
  async (coordination) => {
    const hooks = {
      path: "/fixture/hooks.json",
      edits: ["TERAX_CLI hook codex Stop"],
    };
    const mcp = {
      path: "/fixture/config.toml",
      edits: ['default_tools_approval_mode = "approve"'],
    };
    setup.mockResolvedValue(
      report("ready", {
        coordination,
        files: coordination ? [mcp, hooks] : [hooks],
      }),
    );
    const view = open();
    const codex = row(view, "Codex");
    fireEvent.click(await codex.findByRole("button", { name: "Set up" }));
    const review = within(
      await codex.findByRole("region", { name: /Review the changes/ }),
    );
    const apply = review.getByRole("button", { name: "Apply" });
    const guidance = review.getByText(/Codex.*review hooks/);
    expect(guidance.textContent).toMatch(
      /Approve only matching commands you trust/,
    );
    expect(apply.getAttribute("aria-describedby")).toBe(guidance.id);
    expect(
      review.getByText(hooks.edits[0]).closest("details:not([open])"),
    ).toBeNull();
    if (coordination) {
      expect(
        review.getByText(mcp.edits[0]).closest("details:not([open])"),
      ).toBeNull();
      expect(review.getByText(mcp.path)).toBeTruthy();
    }
    expect(review.getByText(/Restart open Codex sessions/)).toBeTruthy();
    expect(document.activeElement).toBe(codex.getByRole("region"));
    expect(
      review.getByText(/without asking each time|macOS or Linux/),
    ).toBeTruthy();
    expect(Boolean(review.queryByText(/MCP tools/))).toBe(coordination);
    expect(setup).not.toHaveBeenCalledWith("codex", false, "r1");

    setup.mockResolvedValue(report("setUp", { coordination }));
    fireEvent.click(apply);
    fireEvent.click(apply);
    await waitFor(() =>
      expect(codex.getByRole("status").textContent).toBe("Setup saved"),
    );
    expect(Boolean(codex.queryByText(/\/mcp.*agent_start.*terax/))).toBe(
      coordination,
    );
    const help = codex.getByText(/TERAX_CLI.*hook codex/);
    expect(help.closest("details")?.open).toBe(false);
    expect(codex.getByText(/Codex.*review hooks/)).toBeTruthy();
    for (const event of [
      "SessionStart",
      "UserPromptSubmit",
      "PermissionRequest",
      "Stop",
    ])
      expect(help.textContent).toContain(event);
    expect(help.textContent).toContain("hooks.json");
    expect(help.textContent).toContain("trust");
    expect(
      setup.mock.calls.filter(
        ([agent, , revision]) => agent === "codex" && revision,
      ),
    ).toEqual([["codex", false, "r1"]]);
  },
);

it("offers only Remove once an agent is set up", async () => {
  setup.mockResolvedValue(report("setUp"));
  const view = open();
  await view.findByText("Setup saved");
  const codex = row(view, "Codex");
  expect(codex.getAllByRole("button")).toHaveLength(1);
  fireEvent.click(codex.getByRole("button", { name: "Codex details" }));
  flush();
  setup.mockResolvedValue(report("setUp", { files }));
  fireEvent.click(codex.getByRole("button", { name: "Remove" }));
  const review = within(
    await codex.findByRole("region", { name: /Review the changes/ }),
  );
  expect(setup).toHaveBeenLastCalledWith("codex", true, null);
  expect(review.queryByText(/review hooks/)).toBeNull();
  fireEvent.click(review.getByRole("button", { name: "Cancel" }));
  flush();
  expect(codex.queryByRole("region")).toBeNull();
  expect(setup).not.toHaveBeenCalledWith("codex", true, "r1");
});

it("says why an old or unreadable agent cannot be set up", async () => {
  const read = topics.read;
  topics.read = (name) =>
    name === "orchestration:summary"
      ? {
          connectors: [
            {
              kind: "claude",
              available: false,
              version: "2.1.300",
              reason: {
                code: "version_unsupported",
                message: "Claude 2.1.300 is unsupported.",
              },
            },
          ],
        }
      : read(name);
  setup.mockImplementation(async (agent) => {
    if (agent === "codex") throw "config.toml line 4: expected a value";
    return report("tooOld");
  });
  const view = open();
  const claude = row(view, "Claude Code");
  fireEvent.click(await claude.findByRole("button", { name: "Update" }));
  flush();
  expect(claude.getByText("2.1.300")).toBeTruthy();
  expect(claude.getByText("claude update")).toBeTruthy();
  expect(claude.getByText("Claude 2.1.300 is unsupported.")).toBeTruthy();

  const codex = row(view, "Codex");
  expect(codex.getByRole("status").textContent).toBe(
    "Its settings could not be read",
  );
  expect(codex.getByRole("alert").textContent).toBe(
    "config.toml line 4: expected a value",
  );
});

it("explains an old version only with what is known about it", async () => {
  const read = topics.read;
  const reason = { code: "not_installed", message: "Connector unavailable" };
  topics.read = (name) =>
    name === "orchestration:summary"
      ? { connectors: [{ kind: "claude", available: false, reason }] }
      : read(name);
  setup.mockImplementation(async () => report("tooOld"));
  const claude = row(open(), "Claude Code");
  fireEvent.click(await claude.findByRole("button", { name: "Update" }));
  flush();
  expect(claude.getByText("claude update")).toBeTruthy();
  expect(claude.queryByText("Connector unavailable")).toBeNull();
});

it("follows changes from the other window, also during a check, but keeps an open review", async () => {
  let finish: (value: Preview_Serialize) => void = () => {};
  setup.mockImplementation((agent) =>
    agent === "codex"
      ? new Promise((resolve) => {
          finish = resolve;
        })
      : Promise.resolve(report("ready")),
  );
  const view = open();
  await waitFor(() => expect(events.listen).toHaveBeenCalledTimes(2));
  const changed = (agent: string) => {
    for (const [, heard] of events.listen.mock.calls) heard({ payload: agent });
  };
  changed("codex");
  setup.mockImplementation(async (agent) =>
    report(agent === "codex" ? "setUp" : "ready"),
  );
  finish(report("ready"));
  const codex = row(view, "Codex");
  await waitFor(() =>
    expect(codex.getByRole("status").textContent).toBe("Setup saved"),
  );

  const claude = row(view, "Claude Code");
  fireEvent.click(await claude.findByRole("button", { name: "Set up" }));
  await claude.findByRole("region", { name: /Review/ });
  const calls = setup.mock.calls.length;
  changed("claude");
  window.dispatchEvent(new Event("focus"));
  expect(claude.getByRole("region", { name: /Review/ })).toBeTruthy();
  expect(
    setup.mock.calls.slice(calls).filter(([agent]) => agent === "claude"),
  ).toEqual([]);
  fireEvent.click(claude.getByRole("button", { name: "Cancel" }));
  await waitFor(() =>
    expect(
      setup.mock.calls.slice(calls).filter(([agent]) => agent === "claude"),
    ).toHaveLength(1),
  );
});

it("tells the bell only what an agent still needs", async () => {
  setup.mockImplementation(async (agent) =>
    report(agent === "codex" ? "changed" : "setUp"),
  );
  const view = render(() => <BellStates />);
  const row = await view.findByRole("button", { name: /Codex/ });
  expect(row.textContent).toContain("Changed since you set it up");
  expect(view.getAllByRole("button")).toHaveLength(1);
  fireEvent.click(row);
  expect(commands.openSettingsWindow).toHaveBeenCalledWith("agents");
});

it("leaves the bell alone while all is well", async () => {
  setup.mockImplementation(async (agent) =>
    report(agent === "codex" ? "setUp" : "notInstalled"),
  );
  const view = render(() => <BellStates />);
  await waitFor(() => expect(setup).toHaveBeenCalledTimes(2));
  await Promise.resolve();
  flush();
  expect(view.container.textContent).toBe("");
});

it("turns alerts on and keeps the other start commands", async () => {
  vi.mocked(commands.lspDetect).mockImplementation(async (name) =>
    name === "gemini" ? "/usr/local/bin/gemini" : null,
  );
  const view = open();
  fireEvent.click(await view.findByRole("button", { name: "Gemini details" }));
  flush();
  fireEvent.click(view.getByRole("switch", { name: "Gemini alerts" }));
  await waitFor(() =>
    expect(view.getByText("Installed, alerts on")).toBeTruthy(),
  );
  expect(commands.agentEnableHooks).toHaveBeenCalledWith("gemini");

  const command = view.getByRole("textbox", { name: "Gemini start command" });
  fireEvent.input(command, { target: { value: " " } });
  fireEvent.blur(command);
  await view.findByText("Enter a start command.");
  fireEvent.input(command, { target: { value: "gemini --model pro" } });
  fireEvent.blur(command);
  expect(commands.settingsUpdate).toHaveBeenCalledWith(
    {
      agentLaunchCommands: expect.objectContaining({
        claude: "claude",
        gemini: "gemini --model pro",
      }),
    },
    null,
  );
});

it("explains starting access once and distinguishes read-only workers", async () => {
  const view = open();
  await view.findAllByText("Not installed");
  const access = view.getByText("Starting access").closest("[data-setting]");
  expect(access?.textContent).toContain("read-only");
  expect(access?.textContent?.match(/no network/gi)).toHaveLength(1);
});

it("shows the engine's conflict reason and checks again without offering an unsafe edit", async () => {
  const blocked = report("changed", { revision: "", files: [] });
  blocked.status = {
    state: "changed",
    sessions: [],
    canApply: false,
    reason: "The terax MCP entry belongs to another installation.",
    action: "Resolve the conflict, then retry",
  };
  setup.mockResolvedValue(blocked);
  const codex = row(open(), "Codex");
  await codex.findByText(/another installation/);
  expect(codex.queryByRole("button", { name: "Review" })).toBeNull();
  setup.mockResolvedValue(report("ready"));
  fireEvent.click(codex.getByRole("button", { name: "Try again" }));
  await codex.findByRole("button", { name: "Set up" });
  expect(codex.queryByText(/another installation/)).toBeNull();
  expect(setup).not.toHaveBeenCalledWith("codex", false, "");
});

it("withdraws a stale review when the engine can no longer prepare edits", async () => {
  setup.mockResolvedValue(report("setUp"));
  const codex = row(open(), "Codex");
  await codex.findByText("Setup saved");
  fireEvent.click(codex.getByRole("button", { name: "Codex details" }));
  flush();
  setup.mockResolvedValue(report("setUp", { files }));
  fireEvent.click(codex.getByRole("button", { name: "Remove" }));
  const review = within(await codex.findByRole("region"));
  setup.mockRejectedValueOnce("Configuration changed");
  fireEvent.click(review.getByRole("button", { name: "Remove" }));
  await review.findByRole("alert");
  setup.mockResolvedValue(
    report("changed", {
      revision: "",
      files: [],
      status: {
        state: "changed",
        canApply: false,
        sessions: [],
        reason: "Configuration location changed.",
        action: "Resolve the conflict, then retry",
      },
    }),
  );
  fireEvent.click(review.getByRole("button", { name: "Review again" }));
  await codex.findByText(/Configuration location changed/);
  expect(codex.queryByRole("region")).toBeNull();
  expect(codex.queryByRole("button", { name: "Remove" })).toBeNull();
  expect(setup).not.toHaveBeenCalledWith("codex", true, "");
});

const claudeDetails = async () => {
  const view = open();
  const claude = row(view, "Claude Code");
  fireEvent.click(
    await claude.findByRole("button", { name: "Claude Code details" }),
  );
  return claude;
};

const limits: Partial<Preview_Serialize> = {
  limits: "only",
  files: [
    { path: "/home/me/.claude/settings.json", edits: ['"statusLine": {}'] },
  ],
};

it("adds Claude's limits only through a review, and turns them off at once", async () => {
  setup.mockResolvedValue(report("setUp"));
  const claude = await claudeDetails();
  const toggle = await claude.findByRole("switch", {
    name: "Claude usage limits",
  });
  expect(toggle.getAttribute("aria-checked")).toBe("false");

  statusLine.mockRejectedValueOnce("settings.json: expected a value");
  fireEvent.click(toggle);
  expect((await claude.findByRole("alert")).textContent).toBe(
    "settings.json: expected a value",
  );
  expect(claude.queryByRole("button", { name: "Apply" })).toBeNull();

  setup.mockResolvedValue(report("setUp", limits));
  fireEvent.click(toggle);
  const apply = await claude.findByRole("button", { name: "Apply" });
  expect(statusLine).toHaveBeenLastCalledWith(true);
  expect(claude.getByText('"statusLine": {}')).toBeTruthy();
  expect(claude.getByText(/hides its “\? for shortcuts” hint/)).toBeTruthy();
  // Nothing else changes, so nobody has to restart.
  expect(claude.queryByText(/Restart open/)).toBeNull();
  expect(claude.queryByText(/Hooks let/)).toBeNull();
  expect(setup).not.toHaveBeenCalledWith("claude", false, "r1");

  setup.mockResolvedValue(report("setUp"));
  statusLine.mockResolvedValue("on");
  fireEvent.click(apply);
  await waitFor(() =>
    expect(setup).toHaveBeenCalledWith("claude", false, "r1"),
  );
  const on = await claude.findByRole("switch", { name: "Claude usage limits" });
  await waitFor(() => expect(on.getAttribute("aria-checked")).toBe("true"));
  statusLine.mockResolvedValue("off");
  fireEvent.click(on);
  await waitFor(() => expect(statusLine).toHaveBeenLastCalledWith(false));
  expect(claude.queryByRole("button", { name: "Apply" })).toBeNull();
});

it("says in the first setup that it adds the limits", async () => {
  setup.mockResolvedValue(report("ready", { limits: "added" }));
  const claude = row(open(), "Claude Code");
  fireEvent.click(await claude.findByRole("button", { name: "Set up" }));
  expect(
    await claude.findByText(/Hooks let.*how much of your Claude limits/),
  ).toBeTruthy();
});

it("opens the review of the limits when the usage card asks for it", async () => {
  setup.mockResolvedValue(report("setUp", limits));
  askLimits(true);
  flush();
  const view = open();
  const claude = row(view, "Claude Code");
  expect(await claude.findByRole("button", { name: "Apply" })).toBeTruthy();
  expect(limitsAsked()).toBe(false);
  expect(
    row(view, "Codex").queryByRole("button", { name: "Apply" }),
  ).toBeNull();
  fireEvent.click(claude.getByRole("button", { name: "Cancel" }));
  flush();
  expect(claude.queryByRole("button", { name: "Apply" })).toBeNull();
  expect(setup).not.toHaveBeenCalledWith("claude", false, "r1");
});

it("leaves a status line of the person's own alone", async () => {
  setup.mockResolvedValue(report("setUp"));
  statusLine.mockResolvedValue("theirs");
  const claude = await claudeDetails();
  expect(
    await claude.findByText(
      "You already use a status line in Claude, so Terax leaves it alone.",
    ),
  ).toBeTruthy();
  const toggle = claude.getByRole("switch", { name: "Claude usage limits" });
  expect(
    toggle.hasAttribute("disabled") ||
      toggle.getAttribute("aria-disabled") === "true",
  ).toBe(true);
});

it("has no usage limits line where it cannot work", async () => {
  setup.mockResolvedValue(report("setUp"));
  statusLine.mockResolvedValue("unavailable");
  const claude = await claudeDetails();
  await waitFor(() => expect(statusLine).toHaveBeenCalledWith(null));
  expect(claude.queryByText("Usage limits")).toBeNull();
});

it("brings the first screen back in the main window", async () => {
  const view = open();
  fireEvent.click(view.getByRole("button", { name: "Set up agents" }));
  await waitFor(() => expect(main.setFocus).toHaveBeenCalledOnce());
  expect(commands.settingsUpdate).toHaveBeenCalledExactlyOnceWith(
    { welcome: "agents" },
    null,
  );
});
