import { createAgentDecisionReadiness } from "@/features/agents/decisionReadiness";
import { createRoot, createSignal, flush } from "solid-js";
import { expect, it, vi } from "vitest";

const ready = vi.hoisted(() => vi.fn<(ready: boolean) => Promise<void>>());
vi.mock("@/core/commands", () => ({
  commands: { agentDecisionsReady: ready },
}));

it("serializes readiness with withdrawal when the approval surface disappears", async () => {
  let finishAnnouncement!: () => void;
  ready
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishAnnouncement = resolve;
        }),
    )
    .mockResolvedValue(undefined);
  const [available, setAvailable] = createSignal(false);
  const dispose = createRoot((dispose) => {
    createAgentDecisionReadiness(available);
    return dispose;
  });
  flush();
  expect(ready).not.toHaveBeenCalled();

  setAvailable(true);
  flush();
  await Promise.resolve();
  expect(ready.mock.calls).toEqual([[true]]);

  setAvailable(false);
  flush();
  await Promise.resolve();
  expect(ready.mock.calls).toEqual([[true]]);
  finishAnnouncement();
  await vi.waitFor(() => expect(ready.mock.calls).toEqual([[true], [false]]));

  setAvailable(true);
  flush();
  await vi.waitFor(() =>
    expect(ready.mock.calls).toEqual([[true], [false], [true]]),
  );
  dispose();
  await vi.waitFor(() =>
    expect(ready.mock.calls).toEqual([[true], [false], [true], [false]]),
  );
});
