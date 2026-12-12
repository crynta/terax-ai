import { type ClosePlan, type CloseTarget, commands } from "@/core/commands";
import { toast } from "@/ui/toast";
import { createSignal } from "solid-js";

const CLOSE_FLUSH_TIMEOUT_MS = 4000;
const CLOSE_WARNING = "close-save-failed";

export function canOptOutOfClosePrompt(plan: ClosePlan) {
  return (
    plan.dirtyTabIds.length === 0 &&
    plan.busyLeafIds.length > 0 &&
    (plan.target.kind === "tab" ||
      plan.target.kind === "leaf" ||
      plan.target.kind === "window")
  );
}

export function reportError(error: unknown) {
  toast.error("Could not complete the action", {
    description:
      error === "DirtyEditors"
        ? "Save or close unsaved editor tabs before switching workspace."
        : typeof error === "object" && !(error instanceof Error)
          ? JSON.stringify(error)
          : String(error),
  });
}

async function flushBeforeClose() {
  let timeout: ReturnType<typeof setTimeout> | undefined;
  try {
    await Promise.race([
      commands.workspaceFlush(),
      new Promise<never>((_, reject) => {
        timeout = setTimeout(() => {
          reject(new Error("Saving the workspace is taking too long."));
        }, CLOSE_FLUSH_TIMEOUT_MS);
      }),
    ]);
  } finally {
    clearTimeout(timeout);
  }
}

export function createCloseController(
  closeWindow: () => Promise<void>,
  enabled = true,
  disposeLeaves?: (ids: number[]) => void,
) {
  const [pending, setPending] = createSignal<ClosePlan | null>(null);
  let busy: CloseTarget["kind"] | undefined;
  let windowQueued = false;
  let disposed = false;
  let warned = false;
  let closing = false;
  const exited = new Set<number>();

  async function finish() {
    if (disposed || closing) return;
    closing = true;
    try {
      await closeWindow();
    } catch (error) {
      closing = false;
      if (!disposed) reportError(error);
    }
  }

  async function apply(plan: ClosePlan) {
    const result = await commands.workspaceClose(plan);
    disposeLeaves?.(result.disposeLeafIds);
    if (disposed || !result.closeWindow) return;
    try {
      await flushBeforeClose();
    } catch (error) {
      if (disposed) return;
      if (!warned) {
        warned = true;
        toast.error("Could not save workspace", {
          id: CLOSE_WARNING,
          duration: Number.POSITIVE_INFINITY,
          description: String(error),
          action: {
            label: "Close anyway",
            onClick: () => void finish(),
          },
        });
        return;
      }
    }
    await finish();
  }

  async function planAndMaybeClose(target: CloseTarget, reconfirm: boolean) {
    const plan = await commands.workspaceClosePlan(target);
    if (disposed) return;
    if (
      reconfirm ||
      plan.dirtyTabIds.length ||
      plan.busyLeafIds.length ||
      target.kind === "space"
    ) {
      setPending(plan);
    } else {
      await apply(plan);
    }
  }

  async function run(
    target: CloseTarget,
    plan: ClosePlan | null,
    optOut = false,
  ) {
    busy = target.kind;
    try {
      if (optOut && plan && canOptOutOfClosePrompt(plan)) {
        try {
          await commands.settingsUpdate(
            { confirmCloseRunningTerminal: false },
            true,
          );
        } catch (error) {
          if (!disposed)
            console.error("Close-confirmation opt-out failed", error);
        }
        if (disposed) return;
      }
      try {
        if (plan) await apply(plan);
        else await planAndMaybeClose(target, false);
      } catch (error) {
        if (disposed) return;
        if (error !== "StaleClosePlan") throw error;
        await planAndMaybeClose(target, !!plan);
      }
    } catch (error) {
      if (
        !disposed &&
        error !== "LastTab" &&
        !(target.kind === "exitedLeaf" && error === "InvalidValue")
      )
        reportError(error);
    } finally {
      busy = undefined;
      if (windowQueued && !disposed && !closing) {
        windowQueued = false;
        setPending(null);
        await run({ kind: "window" }, null);
      } else queueMicrotask(drainExits);
    }
  }

  function drainExits() {
    if (disposed || closing || busy || pending()) return;
    const next = exited.values().next();
    if (next.done) return;
    exited.delete(next.value);
    void run({ kind: "exitedLeaf", leafId: next.value }, null);
  }

  async function request(target: CloseTarget) {
    if (!enabled || disposed || closing) return;
    if (busy || pending()) {
      if (target.kind === "exitedLeaf") exited.add(target.leafId);
      if (
        target.kind !== "window" ||
        busy === "window" ||
        pending()?.target.kind === "window"
      )
        return;
      if (busy) {
        windowQueued = true;
        return;
      }
      setPending(null);
    }
    await run(target, null);
  }

  async function confirm(optOut = false) {
    const plan = pending();
    if (disposed || busy || !plan) return;
    setPending(null);
    await run(plan.target, plan, optOut);
  }

  return {
    pending,
    request,
    confirm,
    cancel() {
      setPending(null);
      queueMicrotask(drainExits);
    },
    dispose() {
      disposed = true;
      if (warned) toast.dismiss(CLOSE_WARNING);
    },
  };
}
