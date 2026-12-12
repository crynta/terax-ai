// Keep paths and line numbers intact. Quotes, brackets, commas, pipes and
// the horizontal line used between terminal panes delimit individual tokens.
const DELIMITER = /[()[\]{}'",`─‘’“”|]/u;

/** Work in cells, not UTF-16 offsets. A wide glyph's empty second cell
 * belongs to its word, while a typed space separates two words. */
export function wordRange(cells: readonly string[], column: number) {
  let start = Math.max(0, Math.min(column, cells.length - 1));
  let end = start;
  const cell = cells[start];
  if (cell === undefined || DELIMITER.test(cell)) return { start, end };
  const space = /\s/u.test(cell);
  const joins = (value: string) =>
    !DELIMITER.test(value) && /\s/u.test(value) === space;
  while (start > 0 && joins(cells[start - 1])) start--;
  while (end + 1 < cells.length && joins(cells[end + 1])) end++;
  return { start, end };
}

export function lineEndColumn(cells: readonly string[]): number {
  for (let column = cells.length - 1; column > 0; column--)
    if (cells[column].trim()) return column;
  return 0;
}
