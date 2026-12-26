import { error } from "@tauri-apps/plugin-log";

function redactLine(line: string, stack: boolean) {
  // Only interpret source positions in V8 or WebKit stack frames.
  const frame = stack && /^(?:\s+at\s+|[^\s@]*@https?:\/\/)/i.test(line);
  return line.replace(/\bhttps?:\/\/\S+/gi, (url, offset: number) => {
    const clean = url.replace(/^(https?:\/\/)[^/?#]*@/i, "$1[redacted]@");
    const start = clean.search(/[?#]/);
    if (start < 0) return clean;

    const parens = line[offset - 1] === "(";
    const punctuation = parens ? (clean.match(/\),?$/)?.[0] ?? "") : "";
    const end = clean.length - punctuation.length;
    const position = frame ? clean.slice(0, end).match(/:\d+:\d+$/)?.[0] : "";
    return `${clean.slice(0, start + 1)}[redacted]${position ?? ""}${punctuation}`;
  });
}

export function writeReleaseError(
  source: string,
  message: string,
  stack: boolean,
) {
  const redacted = message
    .split("\n")
    .map((line) => redactLine(line, stack))
    .join("\n");
  return error(`[webview] ${source}: ${redacted}`);
}
