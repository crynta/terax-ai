import { commands } from "@/core/commands";
import {
  commands as engine,
  type Preview_Serialize,
  type SetupState,
} from "@/core/settingsBindings";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { beforeAll, beforeEach, expect, it, vi } from "vitest";
import Welcome from "../Welcome";

vi.mock("@/core/commands", () => ({
  commands: { settingsUpdate: vi.fn(async () => 1) },
}));
vi.mock("@/core/settingsBindings", () => ({
  commands: { settingsAgentSetup: vi.fn() },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const file = (agent: string) => ({
  path: `/home/me/.${agent}/settings`,
  edits: [`+ terax hooks for ${agent}`],
});
const report = (
  agent: string,
  state: SetupState,
  extra: Partial<Preview_Serialize> = {},
): Preview_Serialize => ({
  installed: state === "setUp",
  coordination: true,
  revision: `${agent}-1`,
  replacements: 0,
  limits: "none",
  files: ["ready", "needsUpdate"].includes(state) ? [file(agent)] : [],
  status: {
    state,
    reason: "",
    action: "",
    canApply: !["notInstalled", "tooOld", "unavailable"].includes(state),
    sessions: [],
  },
  ...extra,
});
const setup = vi.mocked(engine.settingsAgentSetup);
const says: Record<string, Preview_Serialize> = {};
const writes = () => setup.mock.calls.filter(([, , revision]) => revision);
const answers = () => vi.mocked(commands.settingsUpdate).mock.calls;

// The dialog loads on its own, which takes a while on a busy machine.
beforeAll(() => import("@/ui/dialog-surface"));
beforeEach(() => {
  cleanup();
  vi.clearAllMocks();
  says.claude = report("claude", "ready");
  says.codex = report("codex", "ready");
  setup.mockImplementation(async (agent, _remove, revision) => {
    if (revision) says[agent] = report(agent, "setUp");
    return says[agent];
  });
});

const show = (first?: number | null) => {
  const [tab, setTab] = createSignal(first);
  const [palette, setPalette] = createSignal(false);
  const closed = vi.fn();
  render(() => (
    <Welcome
      kind="agents"
      activeTabId={tab()}
      palette={palette()}
      onClosed={closed}
    />
  ));
  return { setTab, setPalette, closed };
};
const button = (name: string) => screen.findByRole("button", { name });
const setUp = async () => {
  const main = (await button("Set up")) as HTMLButtonElement;
  await waitFor(() => expect(main.disabled).toBe(false));
  fireEvent.click(main);
};
const states = () =>
  screen.getAllByRole("status").map((state) => state.textContent);

it("shows what will change, writes it on the press only, and says what is ready", async () => {
  show();
  await waitFor(() =>
    expect(states()).toEqual(["Ready to set up", "Ready to set up"]),
  );
  fireEvent.click(await button("Review changes"));
  flush();
  const changes = within(
    screen.getByRole("region", { name: "Changes for Claude Code" }),
  );
  expect(changes.getByText("+ terax hooks for claude")).toBeTruthy();
  expect(writes()).toEqual([]);

  await setUp();
  await screen.findByRole("dialog", {
    name: "Claude Code and Codex are ready",
  });
  expect(writes()).toEqual([
    ["claude", false, "claude-1"],
    ["codex", false, "codex-1"],
  ]);
  await waitFor(() =>
    expect(states()).toEqual([
      "Set up",
      "Approve the Terax hooks when Codex asks",
    ]),
  );
  expect(answers()).toEqual([]);
  fireEvent.click(await button("Done"));
  flush();
  expect(answers()).toEqual([[{ welcome: "seen" }, true]]);
});

it("does not press anything for a key that was meant for the terminal", async () => {
  show();
  await waitFor(() => expect(states()[0]).toBe("Ready to set up"));
  expect(document.activeElement?.tagName).not.toBe("BUTTON");
});

it.each([
  [
    "Later",
    () => fireEvent.click(screen.getByRole("button", { name: "Later" })),
  ],
  [
    "Escape",
    () => fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" }),
  ],
])("%s answers it once and writes nothing", async (_name, act) => {
  const { closed } = show();
  await button("Set up");
  act();
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(answers()).toHaveLength(1);
  expect(closed).toHaveBeenCalledOnce();
  expect(writes()).toEqual([]);
});

it("steps aside for a new tab and for the palette, and leaves the focus to them", async () => {
  const first = show(1);
  await button("Set up");
  first.setTab(2);
  flush();
  expect(screen.queryByRole("dialog")).toBeNull();
  const second = show();
  await button("Set up");
  second.setPalette(true);
  flush();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(answers()).toHaveLength(2);
  expect(first.closed).not.toHaveBeenCalled();
  expect(second.closed).not.toHaveBeenCalled();
});

it("steps aside for the first tab in an empty window", async () => {
  const { setTab } = show(null);
  await button("Set up");
  setTab(1);
  flush();
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("stays while the first tab is still being restored", async () => {
  const { setTab } = show();
  setTab(4);
  flush();
  expect(screen.getByRole("dialog")).toBeTruthy();
  setTab(5);
  flush();
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("gives both commands when neither agent is here", async () => {
  says.claude = report("claude", "notInstalled");
  says.codex = report("codex", "notInstalled");
  show();
  expect(await screen.findByText(/claude\.ai\/install/)).toBeTruthy();
  expect(screen.getByText(/codex\/install/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Set up" })).toBeNull();
  expect(await button("Continue")).toBeTruthy();

  says.codex = report("codex", "ready");
  window.dispatchEvent(new Event("focus"));
  await waitFor(() =>
    expect(states()).toEqual(["Not installed", "Ready to set up"]),
  );
});

it("sets up the one that is here and offers the command for the other", async () => {
  says.codex = report("codex", "tooOld");
  show();
  const update = await button("Update Codex");
  expect(update.getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(update);
  flush();
  expect(update.getAttribute("aria-expanded")).toBe("true");
  await setUp();
  await waitFor(() => expect(writes()).toHaveLength(1));
  expect(writes()[0][0]).toBe("claude");
});

it("keeps what worked, names what did not, and can be pressed again", async () => {
  setup.mockImplementation(async (agent, _remove, revision) => {
    if (revision && agent === "codex") throw "config.toml is read-only";
    if (revision) says[agent] = report(agent, "setUp");
    return says[agent];
  });
  show();
  await setUp();
  expect((await screen.findByRole("alert")).textContent).toBe(
    "config.toml is read-only",
  );
  await waitFor(() => expect(states()).toEqual(["Set up", "Ready to set up"]));
  await setUp();
  await waitFor(() => expect(writes()).toHaveLength(3));
  expect(writes()[2][0]).toBe("codex");
});

it("applies only the plan that was on screen when it was pressed", async () => {
  let finish!: () => void;
  setup.mockImplementation(async (agent, _remove, revision) => {
    if (revision && agent === "claude")
      await new Promise<void>((resolve) => {
        finish = resolve;
      });
    return says[agent];
  });
  show();
  await setUp();
  await waitFor(() => expect(writes()).toHaveLength(1));
  says.codex = report("codex", "ready", { revision: "codex-2" });
  window.dispatchEvent(new Event("focus"));
  await Promise.resolve();
  finish();
  await waitFor(() => expect(writes()).toHaveLength(2));
  expect(writes()[1][2]).toBe("codex-1");
});

it("names the sessions to restart", async () => {
  setup.mockImplementation(async (agent, _remove, revision) => {
    if (!revision || agent === "codex")
      return revision ? report(agent, "setUp") : says[agent];
    const next = report(agent, "needsSession");
    if (next.status)
      next.status.sessions = [
        {
          ptyId: 7,
          tabId: 4,
          title: "Fix the tests",
          cwd: "/code/harbor",
          command: "claude --resume 12345678",
          exact: true,
        },
      ];
    return next;
  });
  show();
  await setUp();
  expect(await screen.findByText("Fix the tests")).toBeTruthy();
  expect(screen.getByText("claude --resume 12345678")).toBeTruthy();
});

it("says why a file is left alone and looks again", async () => {
  says.claude = report("claude", "changed", {
    revision: "",
    files: [],
  });
  says.claude.status = {
    state: "changed",
    sessions: [],
    canApply: false,
    reason: "settings.json: disableAllHooks turns off every hook.",
    action: "Change that, then try again.",
  };
  show();
  expect((await screen.findByRole("alert")).textContent).toContain(
    "disableAllHooks",
  );
  says.claude = report("claude", "ready");
  fireEvent.click(await button("Try Claude Code again"));
  await waitFor(() =>
    expect(states()).toEqual(["Ready to set up", "Ready to set up"]),
  );
});

it("offers the usage limits to somebody who is already set up", async () => {
  says.codex = report("codex", "setUp");
  says.claude = report("claude", "setUp", {
    limits: "only",
    files: [file("claude")],
  });
  show();
  await waitFor(() =>
    expect(states()).toEqual(["Usage limits are off", "Set up"]),
  );
  await setUp();
  await waitFor(() => expect(writes()).toHaveLength(1));
});
