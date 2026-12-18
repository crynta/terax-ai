import type { Tab } from "./useTabs";

export const MAX_DYNAMIC_TITLE = 40;

function cwdName(cwd: string): string {
  const parts = cwd.split(/[\\/]/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : "/";
}

function truncate(text: string, max: number): string {
  const chars = Array.from(text);
  return chars.length > max ? `${chars.slice(0, max - 1).join("")}…` : text;
}

function terminalLabel(
  t: Extract<Tab, { kind: "terminal" }>,
  dynamic: string,
): string {
  if (t.customTitle) return t.customTitle;
  if (t.agentLabel) {
    if (dynamic) {
      return dynamic.toLowerCase().startsWith(t.agentLabel.toLowerCase())
        ? dynamic
        : `${t.agentLabel} · ${dynamic}`;
    }
    return t.cwd ? `${t.agentLabel} · ${cwdName(t.cwd)}` : t.agentLabel;
  }
  if (dynamic) return dynamic;
  if (!t.cwd) return t.title;
  return cwdName(t.cwd);
}

/**
 * The label shown on a tab. Non-terminal tabs use their stored title. Terminal
 * tabs prefer a user-set custom name, then the title the running program set
 * (OSC 0/2, `dynamicTitle`), then the last segment of the cwd. Agent tabs keep
 * their launcher label in front so several agent tabs stay distinguishable.
 */
export function labelFor(t: Tab, dynamicTitle?: string | null): string {
  if (t.kind !== "terminal") return t.title;
  return terminalLabel(
    t,
    dynamicTitle ? truncate(dynamicTitle, MAX_DYNAMIC_TITLE) : "",
  );
}

/** Hover text: the untruncated label plus the cwd. */
export function tooltipFor(t: Tab, dynamicTitle?: string | null): string {
  if (t.kind !== "terminal") return t.title;
  const head = terminalLabel(t, dynamicTitle ?? "");
  return t.cwd ? `${head}\n${t.cwd}` : head;
}

/** The program title of a tab's active pane; multi-pane tabs follow focus. */
export function dynamicTitleOf(
  t: Tab,
  titles: Readonly<Record<number, string>>,
): string | null {
  return t.kind === "terminal" ? (titles[t.activeLeafId] ?? null) : null;
}
