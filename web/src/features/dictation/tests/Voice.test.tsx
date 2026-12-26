import type { AgentEntity_Serialize } from "@/core/commands";
import Voice from "@/features/dictation/Voice";
import type { View } from "@/features/dictation/lib/dictation";
import { cleanup, render } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

const recorder = vi.hoisted(() => ({
  toggle: vi.fn(),
  cancel: vi.fn(),
  view: (() => ({ is: "idle" })) as () => View,
}));
const topic = vi.hoisted(() => ({
  agents: (() => undefined) as () =>
    | Record<string, AgentEntity_Serialize>
    | undefined,
}));
vi.mock("@/features/dictation/recorder", () => ({
  dictation: recorder,
  onLevel: () => () => {},
  speaking: () => recorder.view().is === "recording",
  view: () => recorder.view(),
}));
vi.mock("@/features/terminal/terminalAgents", () => ({
  useTerminalAgents: () => () => topic.agents(),
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const running = (agent: string, state = "idle") => ({
  7: { session: { agent, state } } as AgentEntity_Serialize,
});

function show(agents: Record<string, AgentEntity_Serialize>) {
  const [view, setView] = createSignal<View>({ is: "idle" });
  const [all, setAll] = createSignal(agents);
  const [pty, setPty] = createSignal<number | undefined>(7);
  recorder.view = view;
  topic.agents = all;
  let press = () => {};
  const shown = render(() => (
    <Voice
      shortcut="⇧⌘M"
      terminal={() => ({ ptyId: pty() })}
      ref={(toggle) => {
        press = toggle;
      }}
    />
  ));
  const change = (run: () => void) => {
    run();
    flush();
  };
  return {
    button: () => shown.queryByRole("button", { name: "Dictate" }),
    names: () =>
      shown.queryAllByRole("button").map((b) => b.getAttribute("aria-label")),
    press: () => press(),
    view: (next: View) => change(() => setView(next)),
    agents: (next: typeof agents) => change(() => setAll(next)),
    pty: (next?: number) => change(() => setPty(next)),
  };
}

it("offers the voice only where Claude is in front", () => {
  const voice = show(running("claude"));
  expect(voice.button()).not.toBeNull();
  voice.pty(8);
  expect(voice.button()).toBeNull();
  voice.pty(undefined);
  expect(voice.button()).toBeNull();
  voice.pty(7);
  expect(voice.button()).not.toBeNull();
  voice.agents(running("claude", "exited"));
  expect(voice.button()).toBeNull();
  voice.agents(running("codex"));
  expect(voice.button()).toBeNull();
});

it("shows a recording that the shortcut began anywhere", () => {
  const voice = show({});
  voice.press();
  expect(recorder.toggle).toHaveBeenCalledOnce();
  voice.view({ is: "recording", since: Date.now() });
  // A second click where the first one was stops, it does not throw away.
  expect(voice.names()).toEqual(["Cancel (Esc)", "Stop and write"]);
  voice.view({ is: "note", text: "Nothing heard" });
  expect(voice.names()).toEqual(["Close"]);
  voice.view({ is: "idle" });
  expect(voice.names()).toEqual([]);
});
