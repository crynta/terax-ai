import {
  type ClosePlan,
  type CloseTarget,
  commands,
  type Loss,
} from "@/core/commands";
import { errorText } from "@/core/errorText";
import { lossLines } from "@/core/losses";
import { toast } from "@/ui/toast";
import { createSignal } from "solid-js";

const CLOSE_FLUSH_TIMEOUT_MS = 4000;
const CLOSE_WARNING = "close-save-failed";
const QUIT_WAIT = "quit-when-done";
const QUIT_CHECK_MS = 2000;
/** Time to say "Cancel" before Terax quits by itself. */
const QUIT_NOTICE_MS = 15_000;

export function canOptOutOfClosePrompt(plan: ClosePlan) {
  return (
    plan.dirtyTabIds.length === 0 &&
    plan.busyLeafIds.length > 0 &&
    // It is about processes. The work of an agent is always worth a question.
    plan.losses.every(({ kind }) => kind === "process") &&
    (plan.target.kind === "tab" ||
      plan.target.kind === "leaf" ||
      plan.target.kind === "window")
  );
}

const endless = ({ kind }: Loss) => kind === "process" || kind === "session";

/** Agents and answers come to an end. A server or an unsaved file does not. */
export const canWaitToQuit = (plan: ClosePlan) =>
  plan.target.kind === "window" &&
  plan.losses.some((l) => !endless(l) && l.kind !== "file");

export function reportError(error: unknown) {
  toast.error("Could not complete the action", {
    description:
      error === "DirtyEditors"
        ? "Save or close unsaved editor tabs before switching workspace."
        : errorText(error),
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
  let waiting: ReturnType<typeof setTimeout> | undefined;

  function stopWaiting() {
    if (waiting === undefined) return;
    clearTimeout(waiting);
    waiting = undefined;
    toast.dismiss(QUIT_WAIT);
  }

  function sayWaiting(losses: readonly Loss[]) {
    toast.message(
      losses.length ? "Terax quits when this is done" : "Quitting",
      {
        id: QUIT_WAIT,
        duration: Number.POSITIVE_INFINITY,
        description: losses.length
          ? `${lossLines(losses).join(". ")}.`
          : "Everything is done. Terax quits in a few seconds.",
        cancel: { label: "Cancel", onClick: stopWaiting },
        onDismiss: stopWaiting,
      },
    );
  }

  /** What the person saw and cannot wait for may end. Anything new may not. */
  function quitWhenDone() {
    const plan = pending();
    if (disposed || !plan || plan.target.kind !== "window") return;
    setPending(null);
    const key = (l: Loss) => `${l.leafId} ${l.kind} ${l.name}`;
    const accepted = new Set(plan.losses.filter(endless).map(key));
    const left = (losses: readonly Loss[]) =>
      losses.filter((l) => !accepted.has(key(l)));
    let shown = "";
    let free: number | undefined;
    const say = (losses: readonly Loss[]) => {
      const next = lossLines(losses).join();
      if (next === shown) return;
      shown = next;
      sayWaiting(losses);
    };
    const check = async () => {
      // Another question is open. Asking now would replace its plan.
      if (!busy && !pending() && !closing) {
        try {
          const now = await commands.workspaceClosePlan({ kind: "window" });
          if (waiting === undefined || disposed) return;
          const losses = left(now.losses);
          free = losses.length ? undefined : (free ?? Date.now());
          say(losses);
          if (free !== undefined && Date.now() - free >= QUIT_NOTICE_MS) {
            stopWaiting();
            return void run({ kind: "window" }, now);
          }
        } catch (error) {
          console.error("Could not check what still runs", error);
        }
      }
      if (waiting !== undefined && !disposed)
        waiting = setTimeout(check, QUIT_CHECK_MS);
    };
    waiting = setTimeout(check, QUIT_CHECK_MS);
    shown = lossLines(left(plan.losses)).join();
    sayWaiting(left(plan.losses));
    queueMicrotask(drainExits);
  }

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
      plan.losses.length ||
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
    // The question again shows what is left, and starts from there.
    if (target.kind === "window") stopWaiting();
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
    quitWhenDone,
    cancel() {
      setPending(null);
      queueMicrotask(drainExits);
    },
    dispose() {
      disposed = true;
      stopWaiting();
      if (warned) toast.dismiss(CLOSE_WARNING);
    },
  };
}
