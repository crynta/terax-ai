/** The command text behind an OSC 133 `B`/`C` payload; empty for metadata-only payloads. */
export function decodeBlockCommand(raw: string): string {
  if (raw.startsWith("cmdline_url=")) {
    try {
      return decodeURIComponent(raw.slice(12).split(";")[0]);
    } catch {
      return "";
    }
  }
  if (/^(?:aid|cl|cmdline|redraw)=/.test(raw)) return "";
  return raw;
}
