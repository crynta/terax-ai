import { error } from "@tauri-apps/plugin-log";

function redactLine(line: string, stack: boolean) {
  // Only interpret source positions in V8 or WebKit stack frames.
  const frame = stack && /^(?:\s+at\s+|[^@]*@https?:\/\/)/i.test(line);
  // Comma-separated URLs can share a single whitespace-delimited token.
  return line.replace(
    /\bhttps?:\/\/(?:(?!,https?:\/\/)\S)+/gi,
    (url, offset: number) => {
      const clean = url.replace(/^(https?:\/\/)[^/?#]*@/i, "$1[redacted]@");
      const start = clean.search(/[?#]/);
      if (start < 0) return clean;

      const before = line[offset - 1];
      if (before === '"') {
        const close = clean.search(/"(?=,\w+=|$)/);
        if (close > start)
          return `${clean.slice(0, start + 1)}[redacted]${clean.slice(close)}`;
      }
      const parens = before === "(";
      const punctuation = parens ? (clean.match(/\),?$/)?.[0] ?? "") : "";
      const end = clean.length - punctuation.length;
      const position = frame ? clean.slice(0, end).match(/:\d+:\d+$/)?.[0] : "";
      return `${clean.slice(0, start + 1)}[redacted]${position ?? ""}${punctuation}`;
    },
  );
}

export function writeReleaseError(
  source: string,
  message: string,
  stack?: string,
) {
  // V8 includes the message in the stack. WebKit can start with a frame.
  const text = stack ?? message;
  const header = stack?.indexOf(message) ?? -1;
  const firstFrame = header < 0 ? 0 : header + message.length;
  const redacted = text.replace(/[^\r\n]+/g, (line, offset: number) =>
    redactLine(line, stack !== undefined && offset >= firstFrame),
  );
  return error(`[webview] ${source}: ${redacted}`);
}
