const MAX_LINES = 300;
const MAX_CHARS = 24_000;
const HEAD_LINES = 60;

// A cut between the halves of a surrogate pair leaves a lone code unit, which
// is not valid UTF-16 and cannot cross the IPC boundary as a JSON string.
function codePointCut(text: string, index: number): number {
  const code = text.charCodeAt(index);
  return index > 0 && code >= 0xdc00 && code <= 0xdfff ? index - 1 : index;
}

// Keeps head + tail so the AI sees both the command start (errors often print
// early) and the final result, without flooding the context with build noise.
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
    const head = out.slice(0, codePointCut(out, Math.floor(maxChars * 0.25)));
    const tail = out.slice(
      codePointCut(out, out.length - Math.floor(maxChars * 0.75)),
    );
    out = `${head}\n[... output truncated ...]\n${tail}`;
  }
  return out;
}
