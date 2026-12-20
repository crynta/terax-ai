function splitsPair(text: string, index: number): boolean {
  return (
    index > 0 &&
    index < text.length &&
    text.charCodeAt(index) >= 0xdc00 &&
    text.charCodeAt(index) <= 0xdfff &&
    text.charCodeAt(index - 1) >= 0xd800 &&
    text.charCodeAt(index - 1) <= 0xdbff
  );
}

function newestText(text: string, limit: number): string {
  const start = Math.max(0, text.length - limit);
  return text.slice(splitsPair(text, start) ? start + 1 : start);
}

export function changedTerminalText(previous: string, next: string): string {
  if (!previous) return newestText(next, 2048);
  if (next === previous) return "";
  let common = 0;
  while (
    common < previous.length &&
    common < next.length &&
    previous[common] === next[common]
  )
    common++;
  if (common > 0)
    return newestText(
      next.slice(splitsPair(next, common) ? common - 1 : common),
      2048,
    );
  const oldLines = previous.split("\n").slice(-128);
  const newLines = next.split("\n").slice(-128);
  for (
    let overlap = Math.min(oldLines.length, newLines.length);
    overlap > 0;
    overlap--
  ) {
    if (
      oldLines.slice(-overlap).join("\n") ===
      newLines.slice(0, overlap).join("\n")
    )
      return newestText(newLines.slice(overlap).join("\n"), 2048);
  }
  return newestText(next, 2048);
}
