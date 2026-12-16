import { createWindowLifecycle } from "@/app/windowLifecycle";
import {
  type AgentNotification,
  type ClosePlan,
  commands,
  type Tab,
} from "@/core/commands";
import { listenForAgentNotificationEffects } from "@/features/agents/notificationEffects";
import { toast } from "@/ui/toast";
import { cleanup, render } from "@solidjs/testing-library";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

type CloseEvent = { preventDefault(): void };
type FocusEvent = { payload: boolean };

const mocks = vi.hoisted(() => ({
  isTauri: vi.fn(() => true),
  close: vi.fn<() => Promise<void>>(),
  isFocused: vi.fn<() => Promise<boolean>>(),
  setTitle: vi.fn<(_title: string) => Promise<void>>(),
  onCloseRequested:
    vi.fn<(_callback: (event: CloseEvent) => void) => Promise<() => void>>(),
  onFocusChanged:
    vi.fn<(_callback: (event: FocusEvent) => void) => Promise<() => void>>(),
  unsubscribeClose: vi.fn(),
  unsubscribeFocus: vi.fn(),
  unsubscribeEffects: vi.fn(),
  onNotificationEffects:
    vi.fn<
      (
        _callback: (notification: AgentNotification) => void,
      ) => Promise<() => void>
    >(),
}));

vi.mock("@tauri-apps/api/core", () => ({ isTauri: mocks.isTauri }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: vi.fn(() => mocks),
}));
vi.mock("@/core/commands", () => ({
  commands: {
    agentFocus: vi.fn(),
    agentAcknowledge: vi.fn(),
    workspaceClosePlan: vi.fn(),
    workspaceClose: vi.fn(),
    workspaceFlush: vi.fn(),
  },
}));
vi.mock("@/features/agents/notificationEffects", () => ({
  listenForAgentNotificationEffects: mocks.onNotificationEffects,
}));
vi.mock("@/ui/toast", () => ({
  toast: Object.assign(vi.fn(), { error: vi.fn(), dismiss: vi.fn() }),
}));

const tab: Tab = {
  kind: "terminal",
  id: 5,
  title: "Shell",
  cold: false,
  tree: {
    kind: "split",
    id: 18,
    dir: "row",
    children: [
      { kind: "leaf", id: 14, cwd: "C:\\projects\\terax\\src" },
      { kind: "leaf", id: 17 },
    ],
    ratios: [0.5, 0.5],
  },
  activeLeafId: 14,
  cwd: "/projects/terax",
  blocks: false,
  private: false,
};
const closePlan: ClosePlan = {
  target: { kind: "window" },
  closeWindow: true,
  closeTabIds: [5],
  leafIds: [14, 17],
  dirtyTabIds: [],
  busyLeafIds: [],
  affectedSpaceIds: ["default"],
};
const defaults = {
  activeTab: () => tab,
  root: () => "/projects/terax",
  agents: () => undefined,
  assistantVisible: () => false,
  activateAgent: vi.fn(),
};

beforeEach(() => {
  vi.resetAllMocks();
  mocks.isTauri.mockReturnValue(true);
  vi.mocked(getCurrentWindow).mockReturnValue(
    mocks as unknown as ReturnType<typeof getCurrentWindow>,
  );
  mocks.close.mockResolvedValue();
  mocks.isFocused.mockResolvedValue(true);
  mocks.setTitle.mockResolvedValue();
  mocks.onCloseRequested.mockResolvedValue(mocks.unsubscribeClose);
  mocks.onFocusChanged.mockResolvedValue(mocks.unsubscribeFocus);
  mocks.onNotificationEffects.mockResolvedValue(mocks.unsubscribeEffects);
  vi.mocked(commands.agentFocus).mockResolvedValue(null);
  vi.mocked(commands.agentAcknowledge).mockResolvedValue(null);
  vi.mocked(commands.workspaceFlush).mockResolvedValue(null);
  vi.mocked(commands.workspaceClosePlan).mockResolvedValue(closePlan);
  vi.mocked(commands.workspaceClose).mockResolvedValue({
    affectedSpaceIds: [],
    disposeLeafIds: [],
    closeWindow: true,
  });
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  vi.spyOn(document, "hidden", "get").mockReturnValue(false);
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function mount(
  options: Partial<Parameters<typeof createWindowLifecycle>[0]> = {},
) {
  let lifecycle!: ReturnType<typeof createWindowLifecycle>;
  const view = render(() => {
    lifecycle = createWindowLifecycle({ ...defaults, ...options });
    return null;
  });
  return { ...view, ...lifecycle };
}

it("guards the native close event and preserves normal native close after flushing", async () => {
  vi.mocked(commands.workspaceClosePlan).mockResolvedValue({
    ...closePlan,
    busyLeafIds: [14],
  });
  const { close } = mount();
  const onCloseRequested = mocks.onCloseRequested.mock.calls[0][0];
  const original = { preventDefault: vi.fn() };
  onCloseRequested(original);
  expect(original.preventDefault).toHaveBeenCalledOnce();
  await vi.waitFor(() => expect(close.pending()?.busyLeafIds).toEqual([14]));
  expect(commands.workspaceClose).not.toHaveBeenCalled();
  expect(mocks.close).not.toHaveBeenCalled();

  await close.confirm();
  expect(commands.workspaceClose).toHaveBeenCalledExactlyOnceWith({
    ...closePlan,
    busyLeafIds: [14],
  });
  expect(commands.workspaceFlush).toHaveBeenCalledBefore(mocks.close);
  const approved = { preventDefault: vi.fn() };
  onCloseRequested(approved);
  expect(approved.preventDefault).not.toHaveBeenCalled();
});

it("keeps a native window close guarded while a preview iframe has focus", async () => {
  vi.mocked(commands.workspaceClosePlan).mockResolvedValue({
    ...closePlan,
    dirtyTabIds: [9],
  });
  const { close } = mount({
    activeTab: () => ({
      kind: "preview",
      id: 8,
      title: "Preview",
      url: "https://example.test/",
      cold: false,
    }),
  });
  const frame = document.createElement("iframe");
  document.body.append(frame);
  try {
    frame.focus();
    expect(document.activeElement).toBe(frame);
    const event = { preventDefault: vi.fn() };
    mocks.onCloseRequested.mock.calls[0][0](event);
    expect(event.preventDefault).toHaveBeenCalledOnce();
    await vi.waitFor(() => expect(close.pending()?.dirtyTabIds).toEqual([9]));
    expect(commands.workspaceClosePlan).toHaveBeenCalledExactlyOnceWith({
      kind: "window",
    });
    expect(commands.workspaceClose).not.toHaveBeenCalled();
    expect(mocks.close).not.toHaveBeenCalled();
  } finally {
    frame.remove();
  }
});

it("presents a revised close plan when new hazards invalidate a confirmed plan", async () => {
  vi.mocked(commands.workspaceClosePlan)
    .mockResolvedValueOnce({ ...closePlan, busyLeafIds: [14] })
    .mockResolvedValueOnce({ ...closePlan, busyLeafIds: [14, 17] });
  vi.mocked(commands.workspaceClose).mockRejectedValueOnce("StaleClosePlan");
  const { close } = mount();
  await close.request({ kind: "window" });
  flush();
  await close.confirm();
  flush();
  expect(close.pending()?.busyLeafIds).toEqual([14, 17]);
  expect(commands.workspaceFlush).not.toHaveBeenCalled();
  expect(mocks.close).not.toHaveBeenCalled();
});

it("warns on a failed flush and closes only after Close anyway", async () => {
  vi.mocked(commands.workspaceFlush).mockRejectedValueOnce(
    new Error("Disk error"),
  );
  const { close } = mount();
  await close.request({ kind: "window" });
  expect(mocks.close).not.toHaveBeenCalled();
  const warning = vi.mocked(toast.error).mock.calls[0][1];
  expect(warning?.action?.label).toBe("Close anyway");
  warning?.action?.onClick?.(new MouseEvent("click"));
  expect(mocks.close).toHaveBeenCalledOnce();
});

it("recovers from a flush that never resolves", async () => {
  vi.useFakeTimers();
  try {
    vi.mocked(commands.workspaceFlush).mockReturnValueOnce(
      new Promise(() => {}),
    );
    const { close } = mount();
    const closing = close.request({ kind: "window" });
    await vi.advanceTimersByTimeAsync(4000);
    await closing;
    expect(toast.error).toHaveBeenCalledExactlyOnceWith(
      "Could not save workspace",
      expect.objectContaining({
        description: expect.stringContaining("too long"),
      }),
    );
    expect(mocks.close).not.toHaveBeenCalled();
  } finally {
    vi.useRealTimers();
  }
});

it("commits focused visibility, acknowledges only presented activity, and flushes on blur/hidden", async () => {
  const [visible, setVisible] = createSignal<readonly number[] | undefined>([
    14,
  ]);
  const [assistant, setAssistant] = createSignal(false);
  const [active, setActive] = createSignal<Tab>(tab);
  const { focused } = mount({
    activeTab: active,
    visiblePaneIds: visible,
    assistantVisible: assistant,
    agents: () => ({
      8: { leafId: 14, ptyId: 8, activity: "attention" },
      9: { leafId: 17, ptyId: 9, activity: "finished" },
      10: { leafId: 99, ptyId: 10, activity: "attention" },
    }),
  });
  await vi.waitFor(() =>
    expect(commands.agentFocus).toHaveBeenLastCalledWith({
      windowFocused: true,
      visibleLeaves: [14],
      focusedLeaf: 14,
      assistantVisible: false,
    }),
  );
  expect(commands.agentAcknowledge).toHaveBeenCalledExactlyOnceWith({
    kind: "activity",
    ptyIds: [8],
  });
  expect(document.title).toBe("terax — src");
  expect(mocks.setTitle).toHaveBeenCalledExactlyOnceWith("terax — src");

  setVisible([14, 17]);
  setActive({ ...tab, activeLeafId: 17 });
  setAssistant(true);
  flush();
  await vi.waitFor(() =>
    expect(commands.agentFocus).toHaveBeenLastCalledWith({
      windowFocused: true,
      visibleLeaves: [14, 17],
      focusedLeaf: 17,
      assistantVisible: true,
    }),
  );
  expect(commands.agentAcknowledge).toHaveBeenLastCalledWith({
    kind: "activity",
    ptyIds: [8, 9],
  });
  expect(document.title).toBe("terax");

  mocks.onFocusChanged.mock.calls[0][0]({ payload: false });
  window.dispatchEvent(new Event("blur"));
  expect(commands.workspaceFlush).toHaveBeenCalledOnce();
  flush();
  expect(focused()).toBe(false);
  vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  document.dispatchEvent(new Event("visibilitychange"));
  flush();
  await vi.waitFor(() =>
    expect(commands.agentFocus).toHaveBeenLastCalledWith({
      windowFocused: false,
      visibleLeaves: [],
      focusedLeaf: null,
      assistantVisible: false,
    }),
  );
  expect(commands.agentAcknowledge).toHaveBeenCalledTimes(2);
});

it("routes toast activation and disposes listeners, including late registrations", async () => {
  let finishCloseSubscription: (dispose: () => void) => void = () => {};
  mocks.onCloseRequested.mockReturnValueOnce(
    new Promise((resolve) => {
      finishCloseSubscription = resolve;
    }),
  );
  const activateAgent = vi.fn();
  const { unmount } = mount({ activateAgent });
  await vi.waitFor(() => expect(commands.agentFocus).toHaveBeenCalled());
  const notify = vi.mocked(listenForAgentNotificationEffects).mock.calls[0][0];
  const notice: AgentNotification = {
    id: "notification",
    at: 1,
    read: false,
    title: "Codex needs your input",
    body: "Shell",
    kind: "attention",
    source: "terminal",
    agent: "codex",
    tabId: 5,
    leafId: 14,
  };
  notify(notice);
  expect(toast).toHaveBeenCalledWith(
    notice.title,
    expect.objectContaining({
      description: "Shell",
      action: expect.objectContaining({ label: "Open" }),
    }),
  );
  vi.mocked(toast).mock.calls[0][1]?.action?.onClick?.(new MouseEvent("click"));
  await vi.waitFor(() =>
    expect(activateAgent).toHaveBeenCalledExactlyOnceWith(notice),
  );
  unmount();
  finishCloseSubscription(mocks.unsubscribeClose);
  await Promise.resolve();
  expect(mocks.unsubscribeClose).toHaveBeenCalledOnce();
  expect(mocks.unsubscribeFocus).toHaveBeenCalledOnce();
  expect(mocks.unsubscribeEffects).toHaveBeenCalledOnce();
  notify(notice);
  expect(toast).toHaveBeenCalledOnce();
});

it("orders focus IPC and coalesces state while a commit is pending", async () => {
  let resolveFirst = () => {};
  vi.mocked(commands.agentFocus).mockReturnValueOnce(
    new Promise((resolve) => {
      resolveFirst = () => resolve(null);
    }),
  );
  const [visible, setVisible] = createSignal<readonly number[]>([14]);
  const [assistant, setAssistant] = createSignal(false);
  mount({ visiblePaneIds: visible, assistantVisible: assistant });
  await vi.waitFor(() => expect(commands.agentFocus).toHaveBeenCalledOnce());
  setVisible([17]);
  flush();
  setAssistant(true);
  flush();
  expect(commands.agentFocus).toHaveBeenCalledOnce();
  resolveFirst();
  await vi.waitFor(() => expect(commands.agentFocus).toHaveBeenCalledTimes(2));
  expect(commands.agentFocus).toHaveBeenLastCalledWith({
    windowFocused: true,
    visibleLeaves: [17],
    focusedLeaf: null,
    assistantVisible: true,
  });
});

it("supplies a document title without making native calls in a browser", async () => {
  mocks.isTauri.mockReturnValue(false);
  const { close } = mount();
  await close.request({ kind: "window" });
  expect(document.title).toBe("terax — src");
  expect(getCurrentWindow).not.toHaveBeenCalled();
  expect(commands.workspaceClosePlan).not.toHaveBeenCalled();
  expect(commands.agentFocus).not.toHaveBeenCalled();
});
