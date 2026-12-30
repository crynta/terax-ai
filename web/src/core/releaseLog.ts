import { error } from "@tauri-apps/plugin-log";

export function writeReleaseError(event: ErrorEvent | PromiseRejectionEvent) {
  const source = "reason" in event ? "unhandled rejection" : "error";
  const reason =
    "reason" in event ? event.reason : (event.error ?? event.message);
  const failure = reason instanceof Error ? reason : undefined;
  const stack = failure?.stack;
  const text = stack ?? failure?.message ?? String(reason);
  // V8 includes the message in the stack. WebKit can start with a frame.
  const header = failure && Error.prototype.toString.call(failure);
  const firstFrame = header && text.startsWith(header) ? header.length : 0;
  // A query can end with numbers. Only use positions the webview confirmed.
  const frame =
    stack && "filename" in event && event.lineno > 0 && event.colno > 0
      ? event
      : undefined;
  const position = frame ? `:${frame.lineno}:${frame.colno}` : "";
  // An adjacent URL can be part of the private field.
  const redacted = text.replace(/https?:\/\/\S*/gi, (url, offset: number) => {
    const clean = url.replace(/(https?:\/\/)[^/?#]*@/gi, "$1[redacted]@");
    const start = clean.search(/[?#]/);
    if (start < 0) return clean;

    const before = text[offset - 1];
    const punctuation =
      before === '"'
        ? (clean.match(/"$/)?.[0] ?? "")
        : before === "("
          ? (clean.match(/\),?$/)?.[0] ?? "")
          : "";
    const verified =
      frame &&
      offset >= firstFrame &&
      url === frame.filename + position + punctuation;
    return `${clean.slice(0, start + 1)}[redacted]${verified ? position : ""}${punctuation}`;
  });
  return error(`[webview] ${source}: ${redacted}`);
}
