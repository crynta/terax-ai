import type { Tab_Serialize } from "@/core/commands";
import { useTopic } from "@/core/state";
import { forgetAskedUsage } from "@/features/agents/lib/askedUsage";
import { UsageChip } from "@/features/agents/UsageChip";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const watch = vi.hoisted(() => vi.fn(async () => null));
vi.mock("@/core/state", () => ({ useTopic: vi.fn() }));
const ask = vi.hoisted(() => vi.fn());
const settings = vi.hoisted(() => vi.fn(async () => null));
vi.mock("@/core/commands", () => ({
  commands: {
    agentSessionsWatch: watch,
    agentUsageAsk: ask,
    openSettingsWindow: settings,
  },
}));
const line = vi.hoisted(() => vi.fn(async () => "off"));
vi.mock("@/core/settingsBindings", () => ({
  commands: { settingsClaudeStatusLine: line },
}));
vi.stubGlobal(
  "ResizeObserver",
  class {
    observe() {}
    unobserve() {}
    disconnect() {}
  },
);
beforeEach(() => {
  ask.mockReset().mockResolvedValue([]);
});
afterEach(() => {
  cleanup();
  forgetAskedUsage();
  vi.useRealTimers();
  vi.clearAllMocks();
});

const terminal = (id: number, agent: string) => ({
  ptyId: id,
  tabId: id,
  leafId: id,
  session: { agent, sessionId: null, subagents: {} },
});
const tabs = [3, 4, 5].map((id) => ({
  id,
  kind: "terminal",
  activeLeafId: id,
})) as unknown as Tab_Serialize[];

it("follows the session in front and reads files only while there is one", async () => {
  const pane = (ptyId: number, more: object) => ({ ptyId, ...more });
  const topics: Record<string, unknown> = {
    agents: { 3: terminal(3, "codex"), 4: terminal(4, "claude") },
    "agents:found": {
      panes: [
        pane(3, {
          model: "gpt-6.3-astra",
          effort: "high",
          context: { tokens: 700_000, window: 828_400 },
        }),
        pane(4, {
          model: "claude-opus-5-6",
          effort: null,
          context: { tokens: 127_000, window: null },
        }),
      ],
      limits: [
        {
          provider: "codex",
          id: "codex",
          at: Date.now(),
          windows: [
            {
              minutes: 10080,
              usedPercent: 97.6,
              resetsAt: Date.now() + 2 * 864e5,
            },
          ],
        },
      ],
    },
  };
  vi.mocked(useTopic).mockImplementation(((name: string) => ({
    value: topics[name],
  })) as never);
  const [active, setActive] = createSignal(3);
  render(() => <UsageChip tabs={tabs} activeTabId={active()} />);
  const chip = () => screen.queryByRole("button", { name: /usage/ });
  // The limits are rings beside the context figure; the label says them.
  expect(chip()?.textContent).toBe("85%");
  expect(chip()?.querySelectorAll(".usage-rings")).toHaveLength(1);
  expect(chip()?.getAttribute("aria-label")).toBe(
    "Codex usage, GPT-6.3 Astra High, context 85%, Week limit 98% used",
  );
  expect(watch).toHaveBeenLastCalledWith(true);

  fireEvent.click(chip() as HTMLElement);
  expect(await screen.findByText("700K of 828K")).toBeDefined();
  expect(
    screen
      .getByRole("progressbar", { name: "Week" })
      .getAttribute("aria-valuenow"),
  ).toBe("98");
  expect(line).not.toHaveBeenCalled();
  fireEvent.click(chip() as HTMLElement);

  ask.mockRejectedValue(new Error("no answer"));
  setActive(4);
  flush();
  // Claude's limits are not known here, so nothing is said about them.
  expect(chip()?.textContent).toBe("127K");
  fireEvent.click(chip() as HTMLElement);
  fireEvent.click(await screen.findByRole("button", { name: "Turn on" }));
  expect(line).toHaveBeenCalledExactlyOnceWith(null);
  expect(settings).toHaveBeenCalledWith("agents/limits");
  flush();
  expect(screen.queryByRole("dialog")).toBeNull();
  setActive(5);
  flush();
  expect(chip()).toBeNull();
  expect(watch).toHaveBeenLastCalledWith(false);
});

it("keeps the place of a window that started again without a figure", async () => {
  const topics: Record<string, unknown> = {
    agents: { 4: terminal(4, "claude") },
    "agents:found": {
      panes: [],
      limits: [
        {
          provider: "claude",
          id: "claude",
          at: Date.now() - 5 * 36e5,
          windows: [
            { minutes: 300, usedPercent: 95, resetsAt: Date.now() - 6e4 },
            { minutes: 10080, usedPercent: 40, resetsAt: Date.now() + 864e5 },
          ],
        },
      ],
    },
  };
  vi.mocked(useTopic).mockImplementation(((name: string) => ({
    value: topics[name],
  })) as never);
  render(() => <UsageChip tabs={tabs} activeTabId={4} />);
  const chip = screen.getByRole("button");
  expect(chip.textContent).toBe("");
  expect(chip.querySelectorAll(".usage-rings circle")).toHaveLength(3);
  expect(chip.getAttribute("aria-label")).toBe(
    "Claude usage, 5 hours limit started again, Week limit 40% used",
  );
  expect(chip.querySelector("[data-tight]")).toBeNull();
  fireEvent.click(chip);
  expect(await screen.findByText(/^Reset /)).toBeDefined();
  expect(
    screen
      .getByRole("progressbar", { name: "5 hours" })
      .hasAttribute("aria-valuenow"),
  ).toBe(false);
});

it.each([
  ["on", true, false],
  ["theirs", true, false],
  ["unavailable", true, false],
  ["off", false, false],
  ["off", true, true],
])(
  "offers Claude's limits only where they are missing by accident (%s, wanted %s)",
  async (state, wanted, offered) => {
    line.mockResolvedValue(state);
    ask.mockRejectedValue(new Error("no answer"));
    const topics: Record<string, unknown> = {
      agents: { 4: terminal(4, "claude") },
      "agents:found": { panes: [{ ptyId: 4, model: "claude-opus-5-6" }] },
      settings: { claudeUsageLimits: wanted },
    };
    vi.mocked(useTopic).mockImplementation(((name: string) => ({
      value: topics[name],
    })) as never);
    render(() => <UsageChip tabs={tabs} activeTabId={4} />);
    fireEvent.click(screen.getByRole("button"));
    await screen.findByRole("dialog");
    await new Promise((resolve) => setTimeout(resolve));
    flush();
    expect(!!screen.queryByRole("button", { name: "Turn on" })).toBe(offered);
    expect(ask).toHaveBeenCalledTimes(wanted ? 1 : 0);
  },
);

it("is there before the first message and asks for limits nobody has said", async () => {
  vi.useFakeTimers();
  const topics: Record<string, unknown> = {
    agents: { 3: terminal(3, "codex"), 4: terminal(4, "claude") },
  };
  vi.mocked(useTopic).mockImplementation(((name: string) => ({
    value: topics[name],
  })) as never);
  const windows = [
    { minutes: 300, usedPercent: 12, resetsAt: Date.now() + 36e5 },
  ];
  ask.mockImplementation(async (provider: string) => [
    { provider, id: provider, at: Date.now(), windows },
  ]);
  const [active, setActive] = createSignal(4);
  render(() => <UsageChip tabs={tabs} activeTabId={active()} />);
  const chip = () => screen.getByRole("button");
  expect(chip().querySelector(".usage-rings")).toBeNull();
  await vi.advanceTimersByTimeAsync(1000);
  flush();
  expect(ask).toHaveBeenCalledExactlyOnceWith("claude");
  expect(chip().querySelector(".usage-rings")).not.toBeNull();
  expect(chip().getAttribute("aria-label")).toContain("5 hours limit 12% used");

  // Passing through a tab asks nobody, and neither do fresh numbers.
  setActive(3);
  flush();
  await vi.advanceTimersByTimeAsync(300);
  setActive(4);
  flush();
  await vi.advanceTimersByTimeAsync(2000);
  expect(ask).toHaveBeenCalledOnce();
  await vi.advanceTimersByTimeAsync(6 * 6e4);
  fireEvent.click(chip());
  expect(ask).toHaveBeenCalledTimes(2);
});

it("asks again on a click, once at a time, and says when that failed", async () => {
  const at = Date.now();
  const topics: Record<string, unknown> = {
    agents: { 3: terminal(3, "codex") },
    "agents:found": {
      limits: [
        {
          provider: "codex",
          id: "codex",
          at,
          windows: [{ minutes: 300, usedPercent: 40, resetsAt: at + 36e5 }],
        },
      ],
    },
  };
  vi.mocked(useTopic).mockImplementation(((name: string) => ({
    value: topics[name],
  })) as never);
  render(() => <UsageChip tabs={tabs} activeTabId={3} />);
  fireEvent.click(screen.getByRole("button"));
  const again = await screen.findByRole("button", {
    name: "Refresh Codex limits",
  });
  expect(ask).not.toHaveBeenCalled();
  let fail = (_: Error) => {};
  ask.mockReturnValue(new Promise((_, reject) => (fail = reject)));
  fireEvent.click(again);
  flush();
  fireEvent.click(again);
  expect(ask).toHaveBeenCalledExactlyOnceWith("codex");
  expect(again.getAttribute("aria-disabled")).toBe("true");
  fail(new Error("no answer"));
  expect(await screen.findByText("Not refreshed")).toBeDefined();
  // What was known stays.
  expect(
    screen
      .getByRole("progressbar", { name: "5 hours" })
      .getAttribute("aria-valuenow"),
  ).toBe("40");
});

it("keeps the button after an empty answer, and shows no limits once they are off", async () => {
  const [wanted, setWanted] = createSignal(true);
  const topics: Record<string, unknown> = {
    agents: { 4: terminal(4, "claude") },
  };
  vi.mocked(useTopic).mockImplementation(((name: string) => ({
    get value() {
      return name === "settings"
        ? { claudeUsageLimits: wanted() }
        : topics[name];
    },
  })) as never);
  render(() => <UsageChip tabs={tabs} activeTabId={4} />);
  const chip = screen.getByRole("button", { name: /usage/ });
  fireEvent.click(chip);
  const again = await screen.findByRole("button", {
    name: "Refresh Claude limits",
  });
  await vi.waitFor(() => {
    flush();
    expect(again.getAttribute("aria-disabled")).toBeNull();
  });
  ask.mockResolvedValue([
    {
      provider: "claude",
      id: "claude",
      at: Date.now() - 6 * 36e5,
      windows: [
        { minutes: 300, usedPercent: 40, resetsAt: null },
        { minutes: 10080, usedPercent: 21, resetsAt: null },
      ],
    },
  ]);
  fireEvent.click(again);
  // The five hours are over, although nobody said when they would be.
  await vi.waitFor(() => {
    flush();
    expect(chip.getAttribute("aria-label")).toContain("Week limit 21% used");
  });
  setWanted(false);
  flush();
  expect(chip.querySelector(".usage-rings")).toBeNull();
  expect(
    screen.queryByRole("button", { name: "Refresh Claude limits" }),
  ).toBeNull();
});
