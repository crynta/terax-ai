import {
  commands,
  type Preview_Serialize as Preview,
} from "@/core/settingsBindings";
import { listen } from "@tauri-apps/api/event";
import { createSignal, onSettled } from "solid-js";
import { describeError } from "../form";
import type { SetupAgent } from "./state";

/**
 * Reads, reviews, applies and removes the setup of one agent. Settings, the bell
 * menu and the first start use it, and follow changes made in the other window.
 */
export function createAgentSetup(agent: SetupAgent) {
  const [current, setCurrent] = createSignal<Preview>();
  const [plan, setPlan] = createSignal<Preview & { removing: boolean }>();
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  let alive = true;
  let working = false;
  let reviewing = false;
  let stale = false;

  const show = (next?: Preview & { removing: boolean }) => {
    reviewing = next !== undefined;
    setPlan(next);
  };
  let last: Promise<unknown> = Promise.resolve();
  /** Runs one request at a time. `false` when it failed or was not started. */
  function run(action: () => Promise<void>) {
    if (working) return Promise.resolve(false);
    const running = start(action);
    last = running;
    return running;
  }
  async function start(action: () => Promise<void>) {
    working = true;
    setBusy(true);
    setError("");
    let done = true;
    try {
      await action();
    } catch (cause) {
      done = false;
      if (alive) setError(describeError(cause));
    }
    working = false;
    if (!alive) return done;
    setBusy(false);
    if (stale && !reviewing) {
      stale = false;
      void load();
    }
    return done;
  }
  const read = async () => {
    const next = await commands.settingsAgentSetup(agent, false, null);
    if (alive) setCurrent(next);
  };
  const load = () => run(read);
  /** A review on screen stays until the person decides. */
  const refresh = () => {
    if (working || reviewing) stale = true;
    else void load();
  };

  onSettled(() => {
    void load();
    window.addEventListener("focus", refresh);
    const unlisten = listen<string>("terax:agent-setup-changed", (event) => {
      if (event.payload === agent) refresh();
    });
    void unlisten.catch(console.error);
    return () => {
      alive = false;
      window.removeEventListener("focus", refresh);
      void unlisten.then((stop) => stop()).catch(() => {});
    };
  });

  return {
    current,
    status: () => current()?.status ?? undefined,
    plan,
    busy,
    error,
    load,
    review: (removing: boolean) =>
      run(async () => {
        const next = await commands.settingsAgentSetup(agent, removing, null);
        if (!alive) return;
        // A conflict has no reviewable revision, even on removal.
        if (!removing || !next.revision) setCurrent(next);
        if (next.revision && (removing || next.status?.canApply))
          show({ ...next, removing });
        else show();
      }),
    apply: () => {
      const reviewed = plan();
      if (!reviewed) return Promise.resolve(false);
      return run(async () => {
        await commands.settingsAgentSetup(
          agent,
          reviewed.removing,
          reviewed.revision,
        );
        show();
        await read();
      });
    },
    /**
     * Applies the plan a person saw in `current`, for a place without a review
     * of its own. After a failure `current` is what the files say now.
     */
    accept: async (revision: string) => {
      await last;
      return run(async () => {
        try {
          const next = await commands.settingsAgentSetup(
            agent,
            false,
            revision,
          );
          if (alive) setCurrent(next);
        } catch (cause) {
          await read().catch(() => {});
          throw cause;
        }
      });
    },
    cancel: () => {
      setError("");
      show();
      if (stale) {
        stale = false;
        void load();
      }
    },
  };
}

export type AgentSetup = ReturnType<typeof createAgentSetup>;
