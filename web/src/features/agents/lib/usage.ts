import type {
  FoundContext_Serialize,
  FoundLimits_Serialize,
} from "@/core/commands";
import { shortAgent } from "./format";

export type Context = Pick<FoundContext_Serialize, "tokens" | "window">;
export type Limits = FoundLimits_Serialize;
type Window = Limits["windows"][number];

/** From here a session is close to losing its early context. */
export const TIGHT = 80;
/** A limit worth seeing before it stops the work. */
export const LOW = 90;

const capital = (word: string) => word.charAt(0).toUpperCase() + word.slice(1);

/**
 * "claude-opus-5-6" as "Opus 5.6", "gpt-6.3-astra" as "GPT-6.3 Astra". A name
 * that follows neither pattern stays as the provider wrote it.
 */
export function modelName(id?: string | null) {
  if (!id) return "";
  const claude =
    /^claude-([a-z]+)-(\d+(?:-\d{1,2})?)(?:-\d{8})?(?:\[.*\])?$/.exec(id);
  if (claude) return `${capital(claude[1])} ${claude[2].replace("-", ".")}`;
  const gpt = /^gpt-(\d+(?:\.\d+)?)((?:-[a-z]+)*)$/.exec(id);
  if (gpt)
    return [
      `GPT-${gpt[1]}`,
      ...gpt[2].split("-").filter(Boolean).map(capital),
    ].join(" ");
  return id;
}

export const effortName = (effort?: string | null) =>
  effort === "xhigh" ? "Extra high" : capital(effort ?? "");

const count = (tokens: number) =>
  tokens >= 1e6
    ? `${+(tokens / 1e6).toFixed(1)}M`
    : tokens >= 1000
      ? `${Math.round(tokens / 1000)}K`
      : `${tokens}`;

/** How full the context is, when the size of its window is known. */
export const percent = (context?: Context | null) =>
  context?.window
    ? Math.min(100, Math.round((context.tokens / context.window) * 100))
    : undefined;

/** "42%", or "127K" while nobody has said how much fits. */
export function contextText(context?: Context | null) {
  if (!context) return "";
  const full = percent(context);
  return full === undefined ? count(context.tokens) : `${full}%`;
}

export const contextDetail = (context: Context) =>
  context.window
    ? `${count(context.tokens)} of ${count(context.window)} tokens`
    : `${count(context.tokens)} tokens`;

/** The name of a limit is the time after which it starts again. */
export function windowName(minutes: number) {
  if (minutes === 10080) return "Week";
  if (minutes % 1440 === 0) {
    const days = minutes / 1440;
    return days === 1 ? "Day" : `${days} days`;
  }
  if (minutes % 60 === 0) {
    const hours = minutes / 60;
    return hours === 1 ? "Hour" : `${hours} hours`;
  }
  return `${minutes} minutes`;
}

/** The same where every letter counts: "5h". */
export const windowMark = (minutes: number) =>
  minutes < 1440 && minutes % 60 === 0
    ? `${minutes / 60}h`
    : windowName(minutes);

/** "in 40 minutes", "at 22:58", "Sat 22:58" or "2 Jan". */
export function resetText(at: number, now: number, locale?: string) {
  const left = at - now;
  if (left > 0 && left < 60 * 60e3) {
    const minutes = Math.max(1, Math.round(left / 60e3));
    return `in ${minutes} minute${minutes === 1 ? "" : "s"}`;
  }
  const format = (options: Intl.DateTimeFormatOptions) =>
    new Intl.DateTimeFormat(locale, options).format(at);
  const clock = { hour: "numeric", minute: "2-digit" } as const;
  const today = new Date(now).toDateString() === new Date(at).toDateString();
  if (today) return `at ${format(clock)}`;
  return Math.abs(left) < 7 * 864e5
    ? `${format({ weekday: "short" })} ${format(clock)}`
    : format({ day: "numeric", month: "short" });
}

/** How long until a window starts again, in the largest whole unit: "in 3 hours". */
export function resetIn(at: number, now: number) {
  const left = Math.max(0, at - now);
  const unit = (n: number, name: string) =>
    `in ${n} ${name}${n === 1 ? "" : "s"}`;
  if (left < 60 * 60e3)
    return unit(Math.max(1, Math.round(left / 60e3)), "minute");
  if (left < 48 * 36e5) return unit(Math.round(left / 36e5), "hour");
  return unit(Math.round(left / 864e5), "day");
}

/** Nobody has said yet how much is used of a window that started again. */
export const startedAgain = ({ resetsAt }: Window, now: number) =>
  resetsAt != null && resetsAt <= now;

export const limitsOf = (
  all: readonly Limits[] | undefined,
  provider: string,
) =>
  (all ?? [])
    .filter((limits) => limits.provider === provider && limits.windows.length)
    .map((limits) => ({
      ...limits,
      windows: [...limits.windows].sort((a, b) => a.minutes - b.minutes),
    }))
    .sort((a, b) => Number(b.id === provider) - Number(a.id === provider));

/** The one that stops the work first. */
export const tightest = (
  limits: readonly Limits[],
  now: number,
): Window | undefined =>
  limits
    .flatMap(({ windows }) => windows)
    .filter((window) => !startedAgain(window, now))
    .sort((a, b) => b.usedPercent - a.usedPercent)[0];

export const limitTitle = (limits: Limits) =>
  limits.id === limits.provider
    ? shortAgent(limits.provider)
    : `${shortAgent(limits.provider)} · ${limits.id}`;
