/** Style bits of a styled viewport cell. */
export const STYLE_BOLD = 1;
export const STYLE_ITALIC = 2;
export const STYLE_UNDERLINE = 4;
export const STYLE_STRIKE = 8;
export const STYLE_FAINT = 16;

/** Colours as `0xRRGGBB`, already resolved (palette and inverse applied). */
export type CellStyle = {
  readonly fg: number;
  readonly bg: number;
  readonly flags: number;
};

/**
 * One viewport row: its text, and `runs` as flat pairs of `[length,
 * styleIndex]` whose lengths (UTF-16 code units) add up to `text.length`.
 * `wrapped` marks a row that continues the row above (a soft wrap).
 */
export type StyledRow = {
  readonly text: string;
  readonly runs: number[];
  readonly wrapped: boolean;
};

/** Style index of text with the terminal's default colours. */
export const PLAIN_STYLE = -1;

/**
 * The text a phone shows, with colours for its last lines. `lines[i]` styles
 * text line `from + i`; the lines above `from` are plain scrollback.
 */
export type StyledScreen = {
  readonly text: string;
  readonly from: number;
  readonly lines: number[][];
  readonly styles: CellStyle[];
  /** Empty rows below the last line on screen (dropped from `lines`), as after `clear`. */
  readonly blank: number;
};

export type StyledViewport = {
  readonly rows: StyledRow[];
  readonly styles: CellStyle[];
};

/**
 * A cell as the encoder needs it: its text, `null` for the second half of a
 * wide character (which adds nothing), and its style.
 */
export type StyledCell = {
  readonly text: string | null;
  readonly style: CellStyle;
};

const MAX_STYLES = 512;

/**
 * Packs cells into rows of text plus style runs. Trailing blank cells on the
 * default background are dropped, so a row matches the plain text the screen
 * reads (which trims them) while coloured bars keep their width.
 */
export function encodeStyledRows(
  rows: number,
  cols: number,
  cell: (row: number, col: number) => StyledCell,
  defaultBackground: number,
  wrapped: (row: number) => boolean = () => false,
): StyledViewport {
  const styles: CellStyle[] = [];
  const index = new Map<string, number>();
  const styleIndex = (style: CellStyle): number => {
    const key = `${style.fg},${style.bg},${style.flags}`;
    const known = index.get(key);
    if (known !== undefined) return known;
    // A screen with absurdly many styles falls back to the first one.
    if (styles.length >= MAX_STYLES) return 0;
    styles.push(style);
    index.set(key, styles.length - 1);
    return styles.length - 1;
  };
  const out: StyledRow[] = [];
  for (let row = 0; row < rows; row += 1) {
    const cells: { text: string; style: CellStyle }[] = [];
    for (let col = 0; col < cols; col += 1) {
      const current = cell(row, col);
      if (current.text === null) continue;
      cells.push({ text: current.text || " ", style: current.style });
    }
    let end = cells.length;
    // A row that wraps into the next ends mid-line, so its spaces are text.
    const continues = row + 1 < rows && wrapped(row + 1);
    while (
      !continues &&
      end > 0 &&
      cells[end - 1].text.trim() === "" &&
      cells[end - 1].style.bg === defaultBackground &&
      (cells[end - 1].style.flags & (STYLE_UNDERLINE | STYLE_STRIKE)) === 0
    ) {
      end -= 1;
    }
    let text = "";
    const runs: number[] = [];
    for (let i = 0; i < end; i += 1) {
      const piece = cells[i].text;
      const style = styleIndex(cells[i].style);
      text += piece;
      const last = runs.length - 2;
      if (last >= 0 && runs[last + 1] === style) runs[last] += piece.length;
      else runs.push(piece.length, style);
    }
    out.push({ text, runs, wrapped: wrapped(row) });
  }
  return { rows: out, styles };
}

/** `[r, g, b, a]` bytes of a little-endian RGBA word as `0xRRGGBB`. */
export function rgbaWordToRgb(word: number): number {
  return ((word & 0xff) << 16) | (word & 0xff00) | ((word >>> 16) & 0xff);
}

function appendRuns(target: number[], runs: readonly number[]): void {
  for (let i = 0; i < runs.length; i += 2) {
    const last = target.length - 2;
    if (last >= 0 && target[last + 1] === runs[i + 1]) target[last] += runs[i];
    else target.push(runs[i], runs[i + 1]);
  }
}

/**
 * Plain scrollback text followed by the styled visible rows, with soft-wrapped
 * rows joined into one line the way the plain text joins them (including a
 * line that starts in the scrollback and continues on screen). Trailing empty
 * lines are dropped, as the plain text reader drops them.
 */
export function composeStyledScreen(
  scrollback: string,
  viewport: StyledViewport,
): StyledScreen {
  const plain = scrollback === "" ? [] : scrollback.split("\n");
  const styled: { text: string; runs: number[]; rows: number }[] = [];
  for (const row of viewport.rows) {
    const previous = styled[styled.length - 1];
    if (row.wrapped && previous) {
      previous.text += row.text;
      previous.rows += 1;
      appendRuns(previous.runs, row.runs);
    } else if (row.wrapped && plain.length > 0) {
      const head = plain.pop() ?? "";
      const runs = head ? [head.length, PLAIN_STYLE] : [];
      appendRuns(runs, row.runs);
      styled.push({ text: head + row.text, runs, rows: 1 });
    } else {
      styled.push({ text: row.text, runs: [...row.runs], rows: 1 });
    }
  }
  let blank = 0;
  while (styled.length > 0 && styled[styled.length - 1].text === "")
    blank += styled.pop()?.rows ?? 0;
  if (styled.length === 0) {
    while (plain.length > 0 && plain[plain.length - 1].trim() === "")
      plain.pop();
  }
  return {
    text: [...plain, ...styled.map((line) => line.text)].join("\n"),
    from: plain.length,
    lines: styled.map((line) => line.runs),
    styles: viewport.styles,
    blank,
  };
}
