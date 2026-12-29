import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Returned_Serialize } from "@/core/commands";
import ReturnedAgent from "../ReturnedAgent";

const mocks = vi.hoisted(() => ({
  agentReturned: vi.fn(),
  agentReturnedOpen: vi.fn(),
  agentReturnedForget: vi.fn(),
  ptySessionShell: vi.fn(),
}));
vi.mock("@/core/commands", () => ({ commands: mocks }));
vi.mock("@/features/terminal/ghostty/ghosttySession", () => ({
  ghosttyPtyIdForLeaf: () => 9,
}));

const ID = "01a282fb-034e-7d33-a2e1-2f67e48f5bea";
const ended: Returned_Serialize = {
  provider: "claude",
  name: "Fix the login",
  state: "ended",
  argv: ["claude", "--resume", ID],
  cwd: "/work/my app",
};
const write = vi.fn();
const focus = vi.fn();

function show(over: Partial<Returned_Serialize> = {}, wanted = false) {
  mocks.agentReturned.mockResolvedValue({ ...ended, ...over });
  const [asked, setAsked] = createSignal(wanted);
  const view = render(() => (
    <ReturnedAgent
      leafId={3}
      session={`claude:${ID}`}
      wanted={asked()}
      cwd="/work/my app"
      write={write}
      focus={focus}
    />
  ));
  return { ...view, setAsked };
}
const settle = async (ms = 0) => {
  await vi.advanceTimersByTimeAsync(ms);
  flush();
};

beforeEach(() => {
  vi.useFakeTimers();
  mocks.agentReturnedOpen.mockResolvedValue(5);
  mocks.agentReturnedForget.mockResolvedValue(null);
  mocks.ptySessionShell.mockResolvedValue("/bin/zsh");
  write.mockResolvedValue(true);
});
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  vi.useRealTimers();
});

it("starts nothing by itself and continues the exact session with one press", async () => {
  show();
  await settle(5000);
  expect(screen.getByRole("status").textContent).toBe(
    "Fix the loginClaude ended when Terax closed.",
  );
  expect(write).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  await settle();
  expect(write).toHaveBeenCalledExactlyOnceWith(`\x15claude --resume ${ID}\r`);
  expect(focus).toHaveBeenCalledOnce();
  expect(screen.queryByRole("status")).toBeNull();
  // It never started, for example because Claude is not installed any more.
  await settle(10_000);
  expect(screen.getByRole("button", { name: "Continue" })).toBeDefined();
  expect(write).toHaveBeenCalledOnce();
});

it("goes to the folder of the session first", async () => {
  show({ cwd: "/work/it's here" });
  await settle();
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  await settle();
  expect(write.mock.calls[0][0]).toBe(
    `\x15cd '/work/it'\\''s here' && claude --resume ${ID}\r`,
  );
});

it("waits for the shell and opens a new tab when it stays busy", async () => {
  write.mockResolvedValue(false);
  show();
  await settle();
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  await settle(1000);
  expect(mocks.agentReturnedOpen).not.toHaveBeenCalled();
  await settle(4000);
  expect(mocks.agentReturnedOpen).toHaveBeenCalledExactlyOnceWith(3);
});

it("continues once when it was asked for in the Agents list", async () => {
  const { setAsked } = show({}, true);
  await settle();
  expect(write).toHaveBeenCalledOnce();
  setAsked(false);
  await settle(1000);
  expect(write).toHaveBeenCalledOnce();
  expect(screen.queryByRole("status")).toBeNull();
});

it("does not start a session that began elsewhere in the meantime", async () => {
  show();
  await settle();
  mocks.agentReturned.mockResolvedValue({
    ...ended,
    state: "elsewhere",
    argv: [],
  });
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  await settle();
  expect(write).not.toHaveBeenCalled();
  expect(screen.getByRole("status").textContent).toContain(
    "still running outside this terminal",
  );
  fireEvent.click(screen.getByRole("button", { name: "Check again" }));
  await settle();
  expect(mocks.agentReturned).toHaveBeenCalledTimes(3);
});

it.each([
  ["running", "still running in the background", "Show it here"],
  ["folderGone", "Its folder is gone", "Check again"],
  ["missing", "cannot find this Claude session", "Check again"],
  ["notVerified", "cannot tell right now", "Check again"],
] as const)("says the truth when it is %s", async (state, text, button) => {
  show({ state, argv: state === "running" ? ["claude", "attach", "a"] : [] });
  await settle();
  expect(screen.getByRole("status").textContent).toContain(text);
  expect(screen.getByRole("button", { name: button })).toBeDefined();
  fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  await settle();
  expect(mocks.agentReturnedForget).toHaveBeenCalledWith(3);
  expect(screen.queryByRole("status")).toBeNull();
});
