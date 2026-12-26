export function splitsSurrogatePair(text: string, index: number): boolean {
  return (text.codePointAt(index - 1) ?? 0) > 0xffff;
}

export function newestText(text: string, limit: number): string {
  const start = Math.max(0, text.length - limit);
  return text.slice(splitsSurrogatePair(text, start) ? start + 1 : start);
}
