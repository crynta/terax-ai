import { invoke } from "@tauri-apps/api/core";

type Registration = {
  id: number;
  live: boolean;
  fail(error: unknown): void;
};

type Request = { registration: Registration; refresh: boolean };
const pending = new Map<number, Request>();
const retries = new Map<ReturnType<typeof setTimeout>, Request[]>();
let flushQueued = false;

export function registerNativeTick(id: number, fail: (error: unknown) => void) {
  const registration = { id, live: true, fail };
  return {
    request(refresh = false) {
      if (!registration.live) return;
      pending.set(id, {
        registration,
        refresh: refresh || pending.get(id)?.refresh === true,
      });
      if (flushQueued) return;
      flushQueued = true;
      // The native queue already coalesces output, and the renderer has its
      // own frame pacer. Batch all dirty signals from this poll in one invoke.
      queueMicrotask(() => {
        flushQueued = false;
        const batch = [...pending.values()];
        pending.clear();
        void send(batch, 0);
      });
    },
    dispose() {
      registration.live = false;
      pending.delete(id);
      for (const [timer, batch] of retries) {
        if (batch.some(({ registration }) => registration.live)) continue;
        clearTimeout(timer);
        retries.delete(timer);
      }
    },
  };
}

async function send(batch: Request[], attempt: number): Promise<void> {
  const live = batch.filter(({ registration }) => registration.live);
  if (!live.length) return;
  try {
    await invoke("pty_native_tick", {
      ids: live.map(({ registration }) => registration.id),
      refresh: live
        .filter(({ refresh }) => refresh)
        .map(({ registration }) => registration.id),
    });
  } catch (error) {
    if (attempt < 2 && live.some(({ registration }) => registration.live)) {
      const timer = setTimeout(
        () => {
          retries.delete(timer);
          void send(live, attempt + 1);
        },
        50 * 2 ** attempt,
      );
      retries.set(timer, live);
    } else {
      for (const { registration } of live)
        if (registration.live) registration.fail(error);
    }
  }
}
