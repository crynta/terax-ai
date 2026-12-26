import { error } from "@tauri-apps/plugin-log";

function redactLine(line: string, stack: boolean) {
  // Only interpret source positions in V8 or WebKit stack frames.
  const frame = stack && /^(?:\s+at\s+|[^@]*@https?:\/\/)/i.test(line);
  // Handle each scheme separately even when two URLs touch.
  return line.replace(
    /https?:\/\/(?:(?![,;|]?https?:\/\/)\S)*/gi,
    (url, offset: number) => {
      const clean = url.replace(/^(https?:\/\/)[^/?#]*@/i, "$1[redacted]@");
      const start = clean.search(/[?#]/);
      if (start < 0) return clean;

      const before = line[offset - 1];
      // Never copy an arbitrary suffix from a quoted query into the log.
      const punctuation =
        before === '"'
          ? (clean.match(/"(?:,status=[1-5]\d{2})?$/)?.[0] ?? "")
          : before === "("
            ? (clean.match(/\),?$/)?.[0] ?? "")
            : "";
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
  const prefix = text.match(/^[^:\r\n]*: /)?.[0] ?? "";
  const header = prefix + message;
  const firstFrame =
    text.startsWith(header) && /^(\r?\n|$)/.test(text.slice(header.length))
      ? header.length
      : 0;
  const redacted = text.replace(/[^\r\n]+/g, (line, offset: number) =>
    redactLine(line, stack !== undefined && offset >= firstFrame),
  );
  return error(`[webview] ${source}: ${redacted}`);
}
