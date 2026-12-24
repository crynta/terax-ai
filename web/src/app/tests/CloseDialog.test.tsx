import { CloseDialog } from "@/app/CloseDialog";
import { createCloseController, reportError } from "@/app/close";
import {
  type ClosePlan_Serialize as ClosePlan,
  commands,
  type Loss_Serialize as Loss,
} from "@/core/commands";
import { toast, toastEntries } from "@/ui/toast";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("@/core/commands", () => ({
  commands: {
    settingsUpdate: vi.fn(),
    workspaceClosePlan: vi.fn(),
    workspaceClose: vi.fn(),
    workspaceFlush: vi.fn(),
  },
}));

const busyPlan: ClosePlan = {
  target: { kind: "window" },
  closeTabIds: [9],
  leafIds: [12],
  dirtyTabIds: [],
  busyLeafIds: [12],
  affectedSpaceIds: ["default"],
  closeWindow: true,
  losses: [
    {
      kind: "process",
      name: "node",
      agent: null,
      folder: "app",
      leafId: 12,
      tabId: null,
    },
  ],
};

const work = (over: Partial<Loss> = {}): Loss => ({
  kind: "working",
  name: "Fix the login",
  agent: "claude",
  folder: "app",
  leafId: 13,
  tabId: null,
  ...over,
});

const optOutLabel = "Don't ask again about running processes";

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(commands.workspaceClosePlan).mockResolvedValue(busyPlan);
  vi.mocked(commands.workspaceClose).mockResolvedValue({
    closeWindow: true,
    affectedSpaceIds: [],
    disposeLeafIds: [],
  });
  vi.mocked(commands.workspaceFlush).mockResolvedValue(null);
  vi.mocked(commands.settingsUpdate).mockResolvedValue(1);
});
afterEach(() => {
  cleanup();
});

it("discards the opt-out on cancel and saves it durably before confirmed quit", async () => {
  const destroy = vi.fn().mockResolvedValue(undefined);
  let controller!: ReturnType<typeof createCloseController>;
  render(() => {
    controller = createCloseController(destroy);
    return (
      <CloseDialog
        plan={controller.pending()}
        tabs={[]}
        onConfirm={controller.confirm}
        onCancel={controller.cancel}
      />
    );
  });
  await controller.request({ kind: "window" });
  flush();
  const cancel = await screen.findByRole("button", { name: "Cancel" });
  await vi.waitFor(() => expect(document.activeElement).toBe(cancel));
  const checkbox = () => screen.getByRole("checkbox", { name: optOutLabel });
  fireEvent.click(checkbox());
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  flush();
  expect(screen.queryByRole("alertdialog")).toBeNull();
  expect(commands.settingsUpdate).not.toHaveBeenCalled();
  expect(commands.workspaceClose).not.toHaveBeenCalled();
  expect(destroy).not.toHaveBeenCalled();

  await controller.request({ kind: "window" });
  flush();
  await screen.findByRole("alertdialog");
  expect((checkbox() as HTMLInputElement).checked).toBe(false);
  fireEvent.click(checkbox());
  flush();
  fireEvent.click(screen.getByRole("button", { name: "Quit anyway" }));
  await vi.waitFor(() => expect(destroy).toHaveBeenCalledOnce());
  expect(commands.settingsUpdate).toHaveBeenCalledExactlyOnceWith(
    { confirmCloseRunningTerminal: false },
    true,
  );
  expect(commands.settingsUpdate).toHaveBeenCalledBefore(
    vi.mocked(commands.workspaceClose),
  );
  expect(commands.workspaceClose).toHaveBeenCalledBefore(destroy);
});

it.each([
  {
    target: { kind: "tab", tabId: 9 },
    title: "Unsaved changes",
    dirty: [9],
    busy: [],
    message: '"notes.txt" has unsaved changes',
  },
  {
    target: { kind: "leaf", leafId: 12 },
    title: "Close terminal?",
    dirty: [],
    busy: [12],
    message: "Closing this pane will stop it",
  },
  {
    target: { kind: "tabsToRight", anchorId: 1 },
    title: "Close tabs to the right",
    dirty: [],
    busy: [12],
    message: "running in a tab to the right",
  },
  {
    target: { kind: "otherTabs", anchorId: 1 },
    title: "Close other tabs",
    dirty: [9],
    busy: [12],
    message: "discard the changes and stop the process",
  },
  {
    target: { kind: "window" },
    title: "Quit Terax?",
    dirty: [9],
    busy: [12],
    message: "Quitting now ends this",
  },
  {
    target: {
      kind: "deletedPaths",
      env: { kind: "local" },
      paths: ["/notes.txt"],
      dirty: true,
    },
    title: "Unsaved changes",
    dirty: [9],
    busy: [],
    message: "The file has been deleted",
  },
  {
    target: { kind: "space", spaceId: "default" },
    title: "Delete space?",
    dirty: [],
    busy: [12],
    message: "This will remove this space and its tabs",
  },
] as const)(
  "describes and scopes opt-out for $target.kind",
  async ({ target, title, dirty, busy, message }) => {
    render(() => (
      <CloseDialog
        plan={{
          ...busyPlan,
          target:
            target.kind === "deletedPaths"
              ? { ...target, paths: [...target.paths] }
              : target,
          dirtyTabIds: [...dirty],
          busyLeafIds: [...busy],
          losses:
            target.kind === "window"
              ? [...busyPlan.losses, work({ kind: "file", tabId: 9 })]
              : [],
        }}
        tabs={[{ id: 9, title: "notes.txt" }]}
        onConfirm={vi.fn().mockResolvedValue(undefined)}
        onCancel={vi.fn()}
      />
    ));
    // A dialog of an earlier case can still be leaving the page.
    const dialog = (
      await screen.findAllByRole("alertdialog", { name: title })
    ).at(-1);
    expect(dialog?.textContent).toContain(message);
    expect(!!screen.queryByRole("checkbox", { name: optOutLabel })).toBe(
      target.kind === "leaf",
    );
  },
);

it("does not save the preference even when requested programmatically on a mixed plan", async () => {
  vi.mocked(commands.workspaceClosePlan).mockResolvedValue({
    ...busyPlan,
    dirtyTabIds: [9],
    losses: [...busyPlan.losses, work({ kind: "file", tabId: 9 })],
  });
  const controller = createCloseController(async () => {});
  await controller.request({ kind: "window" });
  flush();
  await controller.confirm(true);
  expect(commands.settingsUpdate).not.toHaveBeenCalled();
  expect(commands.workspaceClose).toHaveBeenCalledOnce();
});

it("queues shell exits behind an open confirmation and releases only the leaves Rust removed", async () => {
  const release = vi.fn();
  const closeWindow = vi.fn();
  const controller = createCloseController(closeWindow, true, release);
  try {
    await controller.request({ kind: "window" });
    flush();
    expect(controller.pending()).toEqual(busyPlan);
    await controller.request({ kind: "exitedLeaf", leafId: 18 });
    await controller.request({ kind: "exitedLeaf", leafId: 19 });
    expect(commands.workspaceClosePlan).toHaveBeenCalledTimes(1);
    vi.mocked(commands.workspaceClosePlan).mockImplementation(
      async (target) => ({
        ...busyPlan,
        target,
        closeWindow: false,
        busyLeafIds: [],
        losses: [],
        leafIds: target.kind === "exitedLeaf" ? [target.leafId] : [],
      }),
    );
    vi.mocked(commands.workspaceClose).mockImplementation(async (plan) => ({
      affectedSpaceIds: ["default"],
      disposeLeafIds: plan.leafIds,
      closeWindow: false,
    }));
    controller.cancel();
    flush();
    await vi.waitFor(() =>
      expect(release.mock.calls).toEqual([[[18]], [[19]]]),
    );
    expect(closeWindow).not.toHaveBeenCalled();
  } finally {
    controller.dispose();
  }
});

it.each([true, false])(
  "prioritizes quit when the tab plan is still loading: %s",
  async (loading) => {
    const tab = { kind: "tab", tabId: 9 } as const;
    const controller = createCloseController(vi.fn());
    let resolve!: (plan: ClosePlan) => void;
    vi.mocked(commands.workspaceClosePlan).mockReturnValueOnce(
      new Promise((done) => {
        resolve = done;
      }),
    );
    const request = controller.request(tab);
    if (loading) await controller.request({ kind: "window" });
    resolve({ ...busyPlan, target: tab });
    await request;
    flush();
    if (!loading) await controller.request({ kind: "window" });
    flush();
    expect(controller.pending()?.target).toEqual({ kind: "window" });
    expect(commands.workspaceClose).not.toHaveBeenCalled();
  },
);

it("explains how to switch workspaces after a dirty editor rejection", () => {
  const notify = vi.spyOn(toast, "error");
  try {
    reportError("DirtyEditors");
    expect(notify).toHaveBeenCalledWith("Could not complete the action", {
      description:
        "Save or close unsaved editor tabs before switching workspace.",
    });
  } finally {
    notify.mockRestore();
  }
});

const planWith = (losses: Loss[]): ClosePlan => ({
  ...busyPlan,
  busyLeafIds: losses.flatMap(({ leafId }) => leafId ?? []),
  losses,
});
const server = busyPlan.losses;

function quitting() {
  const destroy = vi.fn().mockResolvedValue(undefined);
  let controller!: ReturnType<typeof createCloseController>;
  render(() => {
    controller = createCloseController(destroy);
    return (
      <CloseDialog
        plan={controller.pending()}
        tabs={[]}
        onConfirm={controller.confirm}
        onCancel={controller.cancel}
        onQuitWhenDone={controller.quitWhenDone}
      />
    );
  });
  const plan = (losses: Loss[]) =>
    vi.mocked(commands.workspaceClosePlan).mockResolvedValue(planWith(losses));
  return { destroy, controller, plan };
}
const waitingToast = () =>
  toastEntries().find(
    ({ notification, closing }) =>
      !closing && notification.id === "quit-when-done",
  )?.notification;

it("quits without a question when everything goes on or can be continued", async () => {
  const { destroy, controller, plan } = quitting();
  plan([]);
  await controller.request({ kind: "window" });
  expect(destroy).toHaveBeenCalledOnce();
});

it("names what would be lost and never offers to stop asking about agents", async () => {
  const { controller, plan } = quitting();
  plan([work(), ...server, work({ kind: "file", name: "main.rs", tabId: 9 })]);
  await controller.request({ kind: "window" });
  flush();
  const dialog = await screen.findByRole("alertdialog");
  expect(
    [...dialog.querySelectorAll("li")].map((item) => item.textContent),
  ).toEqual([
    "Claude is working on “Fix the login”",
    "node is running in app",
    "main.rs has unsaved changes",
  ]);
  expect(screen.queryByRole("checkbox")).toBeNull();
  expect(screen.getByRole("button", { name: "Quit when done" })).toBeDefined();
});

it("does not offer to wait for a server or a file that never ends", async () => {
  const { controller, plan } = quitting();
  plan([...server, work({ kind: "file", name: "main.rs", tabId: 9 })]);
  await controller.request({ kind: "window" });
  flush();
  await screen.findByRole("alertdialog");
  expect(screen.queryByRole("button", { name: "Quit when done" })).toBeNull();
});

it("waits for the agent, tells before it quits, and lets the person stop it", async () => {
  vi.useFakeTimers();
  try {
    const { destroy, controller, plan } = quitting();
    const start = async () => {
      plan([work(), ...server]);
      await controller.request({ kind: "window" });
      flush();
      controller.quitWhenDone();
      flush();
    };
    await start();
    expect(waitingToast()?.description).toBe(
      "Claude is working on “Fix the login”.",
    );
    await vi.advanceTimersByTimeAsync(60_000);
    expect(destroy).not.toHaveBeenCalled();

    plan(server);
    await vi.advanceTimersByTimeAsync(4_000);
    expect(waitingToast()?.title).toBe("Quitting");
    // Something new began. It was never agreed to, so it is waited for.
    plan([work({ kind: "process", name: "cargo", leafId: 12 })]);
    await vi.advanceTimersByTimeAsync(20_000);
    expect(waitingToast()?.description).toBe("cargo is running in app.");
    plan(server);
    await vi.advanceTimersByTimeAsync(3_000);
    waitingToast()?.cancel?.onClick?.(new MouseEvent("click"));
    await vi.advanceTimersByTimeAsync(60_000);
    expect(destroy).not.toHaveBeenCalled();

    await start();
    plan(server);
    await vi.advanceTimersByTimeAsync(20_000);
    expect(destroy).toHaveBeenCalledOnce();
    expect(waitingToast()).toBeUndefined();
  } finally {
    vi.useRealTimers();
  }
});
