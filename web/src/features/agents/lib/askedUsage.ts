import { commands } from "@/core/commands";
import { createSignal } from "solid-js";
import type { Limits } from "./usage";

/** Numbers this old are asked for again when somebody looks. */
const FRESH = 5 * 6e4;

type Asked = {
  limits?: readonly Limits[];
  asking?: boolean;
  failed?: boolean;
  /** When it was last asked, whatever came of it. */
  at?: number;
};

const [asked, setAsked] = createSignal<Readonly<Record<string, Asked>>>({});
const put = (provider: string, next: Asked) =>
  setAsked((all) => ({ ...all, [provider]: { ...all[provider], ...next } }));

export const askedUsage = (provider: string): Asked => asked()[provider] ?? {};

/** Asks the agent itself. It costs no prompt, but starts its program. */
export async function askUsage(provider: string) {
  if (askedUsage(provider).asking) return;
  put(provider, { asking: true, failed: false, at: Date.now() });
  try {
    const limits = await commands.agentUsageAsk(provider);
    put(provider, { limits, asking: false });
  } catch {
    put(provider, { asking: false, failed: true });
  }
}

/** The same, unless the numbers are fresh or were asked for a moment ago. */
export function askOldUsage(provider: string, known: readonly Limits[]) {
  const last = Math.max(
    askedUsage(provider).at ?? 0,
    ...known.map(({ at }) => at),
  );
  if (Date.now() - last > FRESH) void askUsage(provider);
}

/** Without a time for its reset a window is over after its own length. */
const aged = (limits: Limits, now: number): Limits => ({
  ...limits,
  windows: limits.windows.map((window) => {
    const end = limits.at + window.minutes * 6e4;
    return window.resetsAt == null && end <= now
      ? { ...window, resetsAt: end }
      : window;
  }),
});

/** Two sources tell the same limits. The later one is right. */
export function latest(
  found: readonly Limits[] | undefined,
  provider: string,
  now: number,
): Limits[] {
  const all = new Map<string, Limits>();
  for (const limits of [
    ...(found ?? []),
    ...(askedUsage(provider).limits ?? []).map((limits) => aged(limits, now)),
  ]) {
    if (limits.provider !== provider) continue;
    const other = all.get(limits.id);
    if (!other || limits.at > other.at) all.set(limits.id, limits);
  }
  return [...all.values()];
}

export const forgetAskedUsage = () => setAsked({});
