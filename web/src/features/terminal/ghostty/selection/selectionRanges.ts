const DELIMITER = /[()[\]{}'",`─‘’“”|]/u;

export function wordRange(cells: readonly string[], column: number) {
  if (!cells.length) return { start: column, end: column };
  let start = Math.max(0, Math.min(column, cells.length - 1));
  let end = start;
  const spaceAt = (index: number) => {
    // A wide grapheme occupies its own cell and an empty continuation cell.
    const value = cells[index] || cells[index - 1];
    if (!value || DELIMITER.test(value)) return null;
    return /\s/u.test(value);
  };
  const space = spaceAt(start);
  if (space !== null) {
    while (start > 0 && spaceAt(start - 1) === space) start--;
    while (end + 1 < cells.length && spaceAt(end + 1) === space) end++;
  }
  return { start, end };
}
