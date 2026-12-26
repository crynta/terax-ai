import { error } from "@tauri-apps/plugin-log";

export function writeReleaseError(source: string, message: string) {
  const redacted = message.replace(
    /\bhttps?:\/\/[^\s"<>]+/gi,
    (url, offset: number) => {
      const clean = url.replace(/^(https?:\/\/)[^/?#]*@/i, "$1[redacted]@");
      const start = clean.search(/[?#]/);
      if (start < 0) return clean;

      // Only stack frames have a source location outside the URL.
      const line = message.slice(message.lastIndexOf("\n", offset) + 1, offset);
      const frame = /^\s*at\s/.test(line) || line.endsWith("@");
      const location = frame ? clean.match(/:\d+:\d+\)?$/)?.[0] : "";
      return `${clean.slice(0, start + 1)}[redacted]${location ?? ""}`;
    },
  );
  return error(`[webview] ${source}: ${redacted}`);
}
