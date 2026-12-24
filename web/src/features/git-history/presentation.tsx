import { errorText } from "@/core/errorText";
import type { JSX } from "@solidjs/web";

/** Narrow panes keep the subject and the date and give up the other columns. */
export const COMMIT_COLUMNS =
  "grid grid-cols-[var(--rail)_minmax(0,1fr)_96px] items-center gap-3 @min-[32rem]:grid-cols-[var(--rail)_minmax(0,1fr)_140px_96px] @min-[46rem]:grid-cols-[var(--rail)_60px_minmax(0,1fr)_160px_96px_116px]";
export const WIDE_ONLY = "hidden @min-[46rem]:flex";
export const AUTHOR_COLUMN = "hidden @min-[32rem]:inline-flex";

export function basename(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : path;
}

export function dirname(path: string): string {
  const normalized = path.replace(/\\/g, "/");
  const index = normalized.lastIndexOf("/");
  if (index <= 0) return "";
  return normalized.slice(0, index);
}

export function normalizeError(error: unknown): string {
  if (typeof error === "string") return errorText(error);
  if (error && typeof error === "object" && "message" in error) {
    const message = (error as { message?: unknown }).message;
    if (typeof message === "string") return errorText(message);
  }
  return "Unknown error";
}

export function absoluteTime(secs: number): string {
  if (!secs) return "";
  return new Date(secs * 1000).toLocaleString(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function authorInitials(name: string): string {
  const trimmed = (name ?? "").trim();
  if (!trimmed) return "?";
  const parts = trimmed.split(/\s+/);
  if (parts.length === 1) return parts[0].charAt(0).toUpperCase();
  return (parts[0].charAt(0) + parts[parts.length - 1].charAt(0)).toUpperCase();
}

const AUTHOR_TINTS = [
  "#7aa2f7", // soft blue
  "#bb9af7", // soft purple
  "#9ece6a", // soft green
  "#e0af68", // soft amber
  "#f7768e", // soft rose
  "#73daca", // soft teal
  "#ff9e64", // soft orange
  "#b4f9f8", // pale cyan
];

export function authorTint(key: string): string {
  let hash = 0;
  for (let i = 0; i < key.length; i++) {
    hash = (hash * 31 + key.charCodeAt(i)) | 0;
  }
  return AUTHOR_TINTS[Math.abs(hash) % AUTHOR_TINTS.length];
}

export function compactDate(secs: number): string {
  if (!secs) return "";
  const d = new Date(secs * 1000);
  const now = new Date();
  const sameYear = d.getFullYear() === now.getFullYear();
  const month = d.toLocaleString(undefined, { month: "short" });
  const day = String(d.getDate()).padStart(2, "0");
  if (sameYear) {
    const hh = String(d.getHours()).padStart(2, "0");
    const mm = String(d.getMinutes()).padStart(2, "0");
    return `${month} ${day}  ${hh}:${mm}`;
  }
  return `${month} ${day} ${d.getFullYear()}`;
}

export function statusTone(code: string): string {
  switch (code.toUpperCase()) {
    case "A":
      return "text-emerald-600 dark:text-emerald-400";
    case "M":
      return "text-amber-600 dark:text-amber-300";
    case "D":
      return "text-rose-600 dark:text-rose-400";
    case "R":
    case "C":
      return "text-sky-600 dark:text-sky-300";
    default:
      return "text-muted-foreground";
  }
}

export function highlight(text: string, query: string): JSX.Element {
  if (!query) return text;
  const lower = text.toLowerCase();
  const needle = query.toLowerCase();
  const index = lower.indexOf(needle);
  if (index < 0) return text;
  let start = index;
  let end = index + needle.length;
  if (lower.length !== text.length) {
    let offset = 0;
    let original = 0;
    for (const char of text) {
      if (offset <= index) start = original;
      offset += char.toLowerCase().length;
      original += char.length;
      if (offset >= end) {
        end = original;
        break;
      }
    }
  }
  return (
    <>
      {text.slice(0, start)}
      <mark class="rounded-sm bg-primary/25 px-0.5 text-foreground">
        {text.slice(start, end)}
      </mark>
      {text.slice(end)}
    </>
  );
}
