import type { NotificationEffect } from "@/core/commands";
import { describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => {
  let dispatch: ((event: { payload: NotificationEffect }) => void) | undefined;
  const unlisten = vi.fn();
  return {
    unlisten,
    listen: vi.fn(
      async (
        _event: string,
        callback: (event: { payload: NotificationEffect }) => void,
      ) => {
        dispatch = callback;
        return unlisten;
      },
    ),
    dispatch: (payload: NotificationEffect) => dispatch?.({ payload }),
    play: vi.fn(),
  };
});

vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({ listen: mocks.listen }),
}));
vi.mock("@shared/modules/agents/lib/sound", () => ({
  playAgentNotificationSound: mocks.play,
}));

import { listenForAgentNotificationEffects } from "../notificationEffects";

const notification = {
  source: "terminal",
  agent: "codex",
  kind: "attention",
  tabId: 1,
  leafId: 2,
  id: "n1",
  at: 100,
  read: false,
  title: "Codex needs your input",
  body: null,
} satisfies NotificationEffect["notification"];

describe("agent notification presentation effects", () => {
  it("displays toasts and plays only the sound requested by Rust", async () => {
    const showToast = vi.fn();
    const stop = await listenForAgentNotificationEffects(showToast);
    expect(mocks.listen).toHaveBeenCalledWith(
      "terax:agent-notification-effect",
      expect.any(Function),
    );
    mocks.dispatch({ notification, delivery: "toast", sound: false });
    expect(showToast).toHaveBeenCalledWith(notification);
    expect(mocks.play).not.toHaveBeenCalled();

    mocks.dispatch({ notification, delivery: "native", sound: true });
    await vi.waitFor(() => expect(mocks.play).toHaveBeenCalledOnce());
    expect(showToast).toHaveBeenCalledOnce();

    stop();
    stop();
    mocks.dispatch({ notification, delivery: "toast", sound: false });
    expect(showToast).toHaveBeenCalledOnce();
    expect(mocks.unlisten).toHaveBeenCalledOnce();
  });

  it("drops a queued sound when the consumer detaches", async () => {
    mocks.play.mockClear();
    const stop = await listenForAgentNotificationEffects(vi.fn());
    mocks.dispatch({ notification, delivery: "native", sound: true });
    stop();
    await vi.dynamicImportSettled();
    expect(mocks.play).not.toHaveBeenCalled();
  });
});
