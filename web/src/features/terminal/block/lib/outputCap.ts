import { newestText, splitsSurrogatePair } from "@/features/terminal/lib/utf16";

const MAX_LINES = 300;
const MAX_CHARS = 24_000;
const HEAD_LINES = 60;

export function capAttachOutput(
  text: string,
  maxLines = MAX_LINES,
  maxChars = MAX_CHARS,
): string {
  let out = text;
  const lines = out.split("\n");
  if (lines.length > maxLines) {
    const head = lines.slice(0, HEAD_LINES);
    const tail = lines.slice(lines.length - (maxLines - HEAD_LINES));
    const dropped = lines.length - maxLines;
    out = [...head, `[... ${dropped} lines truncated ...]`, ...tail].join("\n");
  }
  if (out.length > maxChars) {
    const end = Math.floor(maxChars * 0.25);
    const head = out.slice(0, splitsSurrogatePair(out, end) ? end - 1 : end);
    const tail = newestText(out, Math.floor(maxChars * 0.75));
    out = `${head}\n[... output truncated ...]\n${tail}`;
  }
  return out;
}
