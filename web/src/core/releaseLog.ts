import { error } from "@tauri-apps/plugin-log";

function redactLine(line: string, event?: ErrorEvent) {
  // A query can end with numbers that look like a stack position.
  const frame =
    event?.filename &&
    event.lineno > 0 &&
    event.colno > 0 &&
    /^(?:\s+at\s+|[^@]*@https?:\/\/)/i.test(line)
      ? event
      : undefined;
  // A second URL without whitespace can be part of the private field.
  return line.replace(/https?:\/\/\S*/gi, (url, offset: number) => {
    const clean = url.replace(/(https?:\/\/)[^/?#]*@/gi, "$1[redacted]@");
    const start = clean.search(/[?#]/);
    if (start < 0) return clean;

    const before = line[offset - 1];
    // Never copy an arbitrary suffix from a quoted query into the log.
    const punctuation =
      before === '"'
        ? (clean.match(/"$/)?.[0] ?? "")
        : before === "("
          ? (clean.match(/\),?$/)?.[0] ?? "")
          : "";
    const position = frame ? `:${frame.lineno}:${frame.colno}` : "";
    const verified = frame && url === frame.filename + position + punctuation;
    return `${clean.slice(0, start + 1)}[redacted]${verified ? position : ""}${punctuation}`;
  });
}

export function writeReleaseError(
  source: string,
  message: string,
  stack?: string,
  name?: string,
  event?: ErrorEvent,
) {
  // V8 includes the message in the stack. WebKit can start with a frame.
  const text = stack ?? message;
  const header = name && message ? `${name}: ${message}` : name || message;
  const firstFrame =
    text.startsWith(header) && /^(\r?\n|$)/.test(text.slice(header.length))
      ? header.length
      : 0;
  const redacted = text.replace(/[^\r\n]+/g, (line, offset: number) =>
    redactLine(
      line,
      stack !== undefined && offset >= firstFrame ? event : undefined,
    ),
  );
  return error(`[webview] ${source}: ${redacted}`);
}
