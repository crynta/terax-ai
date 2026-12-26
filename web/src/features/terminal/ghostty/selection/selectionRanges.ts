const DELIMITER = /[()[\]{}'",`─‘’“”|]/u;

export function wordRange(cells: readonly string[], column: number) {
  let start = Math.max(0, Math.min(column, cells.length - 1));
  let end = start;
  const spaceAt = (index: number) => {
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

export function lineEndColumn(cells: readonly string[]): number {
  for (let column = cells.length - 1; column >= 0; column--) {
    if (cells[column] && cells[column] !== " ")
      return cells[column + 1] === "" ? column + 1 : column;
  }
  return 0;
}
