import { CloseDialog } from "@/app/CloseDialog";
import { toast } from "@/ui/toast";
import { createCloseController, reportError } from "@/app/close";
import { type ClosePlan, commands } from "@/core/commands";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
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
};

const optOutLabel = "Don't ask again about running processes";

beforeEach(() => {
  Object.defineProperties(HTMLDialogElement.prototype, {
    showModal: {
      configurable: true,
      value(this: HTMLDialogElement) {
        this.setAttribute("open", "");
        this.querySelector<HTMLElement>("[autofocus]")?.focus();
      },
    },
    close: {
      configurable: true,
      value(this: HTMLDialogElement) {
        this.removeAttribute("open");
      },
    },
  });
  vi.resetAllMocks();
  vi.mocked(commands.workspaceClosePlan).mockResolvedValue(busyPlan);
  vi.mocked(commands.workspaceClose).mockResolvedValue({
    closeWindow: true,
    affectedSpaceIds: [],
    disposeLeafIds: [],
  });
  vi.mocked(commands.workspaceFlush).mockResolvedValue(null);
  vi.mocked(commands.settingsUpdate).mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
});

it("discards the opt-out on cancel and saves it durably before confirmed quit", async () => {
  const destroy = vi.fn().mockResolvedValue(undefined);
  let controller!: ReturnType<typeof createCloseController>;
  const { getByRole, queryByRole } = render(() => {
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
  expect(document.activeElement).toBe(getByRole("button", { name: "Cancel" }));
  const checkbox = () => getByRole("checkbox", { name: optOutLabel });
  fireEvent.click(checkbox());
  fireEvent.click(getByRole("button", { name: "Cancel" }));
  flush();
  expect(queryByRole("dialog")).toBeNull();
  expect(commands.settingsUpdate).not.toHaveBeenCalled();
  expect(commands.workspaceClose).not.toHaveBeenCalled();
  expect(destroy).not.toHaveBeenCalled();

  await controller.request({ kind: "window" });
  flush();
  expect((checkbox() as HTMLInputElement).checked).toBe(false);
  fireEvent.click(checkbox());
  flush();
  fireEvent.click(getByRole("button", { name: "Quit Anyway" }));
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
    title: "Unsaved Changes",
    dirty: [9],
    busy: [],
    message: '"notes.txt" has unsaved changes',
  },
  {
    target: { kind: "leaf", leafId: 12 },
    title: "Close Terminal?",
    dirty: [],
    busy: [12],
    message: "Closing this pane will terminate it",
  },
  {
    target: { kind: "tabsToRight", anchorId: 1 },
    title: "Close Tabs to the Right",
    dirty: [],
    busy: [12],
    message: "running in a tab to the right",
  },
  {
    target: { kind: "otherTabs", anchorId: 1 },
    title: "Close Other Tabs",
    dirty: [9],
    busy: [12],
    message: "discard the changes and terminate the process",
  },
  {
    target: { kind: "window" },
    title: "Quit Terax?",
    dirty: [9],
    busy: [12],
    message: "Quitting will terminate it and discard the changes",
  },
  {
    target: {
      kind: "deletedPaths",
      env: { kind: "local" },
      paths: ["/notes.txt"],
      dirty: true,
    },
    title: "Unsaved Changes",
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
  ({ target, title, dirty, busy, message }) => {
    const { getByRole, queryByRole, getByText } = render(() => (
      <CloseDialog
        plan={{
          ...busyPlan,
          target:
            target.kind === "deletedPaths"
              ? { ...target, paths: [...target.paths] }
              : target,
          dirtyTabIds: [...dirty],
          busyLeafIds: [...busy],
        }}
        tabs={[{ id: 9, title: "notes.txt" }]}
        onConfirm={vi.fn().mockResolvedValue(undefined)}
        onCancel={vi.fn()}
      />
    ));
    expect(getByRole("dialog", { name: title })).toBeTruthy();
    expect(getByText(message, { exact: false })).toBeTruthy();
    expect(!!queryByRole("checkbox", { name: optOutLabel })).toBe(
      target.kind === "leaf",
    );
  },
);

it("does not save the preference even when requested programmatically on a mixed plan", async () => {
  vi.mocked(commands.workspaceClosePlan).mockResolvedValue({
    ...busyPlan,
    dirtyTabIds: [9],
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
