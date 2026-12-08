import { describe, expect, it } from "vitest";
import {
  type CellStyle,
  composeStyledScreen,
  encodeStyledRows,
  PLAIN_STYLE,
  rgbaWordToRgb,
  STYLE_BOLD,
  STYLE_UNDERLINE,
  type StyledCell,
} from "./styledViewport";

const BG = 0x101010;
const plain: CellStyle = { fg: 0xdddddd, bg: BG, flags: 0 };
const red: CellStyle = { fg: 0xff0000, bg: BG, flags: STYLE_BOLD };
const bar: CellStyle = { fg: 0xffffff, bg: 0x0000ff, flags: 0 };

function grid(rows: StyledCell[][]) {
  return (row: number, col: number): StyledCell =>
    rows[row]?.[col] ?? { text: "", style: plain };
}

const cell = (text: string | null, style = plain): StyledCell => ({
  text,
  style,
});

describe("encodeStyledRows", () => {
  it("packs cells into text and merged style runs", () => {
    const viewport = encodeStyledRows(
      1,
      6,
      grid([[cell("o"), cell("k"), cell(" "), cell("e", red), cell("r", red)]]),
      BG,
    );
    expect(viewport.rows[0].text).toBe("ok er");
    expect(viewport.rows[0].runs).toEqual([3, 0, 2, 1]);
    expect(viewport.styles).toEqual([plain, red]);
  });

  it("skips the second half of a wide character and blanks become spaces", () => {
    const viewport = encodeStyledRows(
      1,
      4,
      grid([[cell("中"), cell(null), cell(""), cell("x")]]),
      BG,
    );
    expect(viewport.rows[0].text).toBe("中 x");
    expect(viewport.rows[0].runs).toEqual([3, 0]);
  });

  it("drops trailing blanks on the default background but keeps coloured bars", () => {
    const viewport = encodeStyledRows(
      2,
      4,
      grid([
        [cell("a"), cell(" "), cell(" ")],
        [cell("b"), cell(" ", bar), cell(" ", bar)],
      ]),
      BG,
    );
    expect(viewport.rows.map((row) => row.text)).toEqual(["a", "b  "]);
    expect(viewport.rows[1].runs).toEqual([1, 0, 2, 1]);
  });

  it("keeps the spaces of a row that wraps into the next", () => {
    const viewport = encodeStyledRows(
      2,
      3,
      grid([[cell("a"), cell(" "), cell(" ")], [cell("b")]]),
      BG,
      (row) => row === 1,
    );
    expect(viewport.rows[0].text).toBe("a  ");
    expect(viewport.rows[1]).toMatchObject({ text: "b", wrapped: true });
  });

  it("keeps underlined blanks", () => {
    const under: CellStyle = { ...plain, flags: STYLE_UNDERLINE };
    const viewport = encodeStyledRows(
      1,
      3,
      grid([[cell("a"), cell(" ", under)]]),
      BG,
    );
    expect(viewport.rows[0].text).toBe("a ");
  });
});

describe("composeStyledScreen", () => {
  const row = (text: string, wrapped = false) => ({
    text,
    runs: text ? [text.length, 0] : [],
    wrapped,
  });

  it("puts plain scrollback above the styled rows and drops trailing empty rows", () => {
    const screen = composeStyledScreen("one\ntwo", {
      rows: [row("three"), row("four"), row(""), row("")],
      styles: [plain],
    });
    expect(screen.text).toBe("one\ntwo\nthree\nfour");
    expect(screen.from).toBe(2);
    expect(screen.blank).toBe(2);
    expect(screen.lines).toEqual([
      [5, 0],
      [4, 0],
    ]);
  });

  it("joins soft-wrapped rows into one line, as the plain text does", () => {
    const screen = composeStyledScreen("", {
      rows: [row("abc"), row("def", true), row("g")],
      styles: [plain],
    });
    expect(screen.text).toBe("abcdef\ng");
    expect(screen.blank).toBe(0);
    expect(screen.lines).toEqual([
      [6, 0],
      [1, 0],
    ]);
  });

  it("continues a line that started in the scrollback, its start unstyled", () => {
    const screen = composeStyledScreen("top\nhead", {
      rows: [row("tail", true), row("next")],
      styles: [plain],
    });
    expect(screen.text).toBe("top\nheadtail\nnext");
    expect(screen.from).toBe(1);
    expect(screen.lines[0]).toEqual([4, PLAIN_STYLE, 4, 0]);
  });

  it("an empty screen keeps the scrollback without its trailing blank lines", () => {
    const screen = composeStyledScreen("a\n\n", {
      rows: [row("")],
      styles: [],
    });
    expect(screen.text).toBe("a");
    expect(screen.from).toBe(1);
    expect(screen.lines).toEqual([]);
  });
});

describe("rgbaWordToRgb", () => {
  it("reads the bytes [r, g, b, a] of a little-endian word", () => {
    expect(rgbaWordToRgb(0xff_33_22_11)).toBe(0x112233);
    expect(rgbaWordToRgb(0x80_00_00_ff)).toBe(0xff0000);
  });
});
