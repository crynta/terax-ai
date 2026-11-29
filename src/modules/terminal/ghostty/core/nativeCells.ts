import type { GhosttyGpuGlyph } from "@/modules/terminal/ghostty/GhosttyTerminalModel";
import type {
  Rgb,
  TerminalCellReader,
} from "@/modules/terminal/ghostty/core/packedCells";
import { CellFlags } from "@terax/ghostty-core/protocol";

export class NativeCellView implements TerminalCellReader {
  private readonly codepoints: Uint32Array;
  private readonly cellFlags: Uint8Array;
  private readonly widths: Uint8Array;
  private readonly styles: Uint8Array;
  private readonly graphemes: Uint16Array;
  private readonly fg: Uint32Array;
  private readonly bg: Uint32Array;
  private readonly ul: Uint32Array;

  constructor(readonly length: number) {
    this.codepoints = new Uint32Array(length);
    this.cellFlags = new Uint8Array(length);
    this.widths = new Uint8Array(length);
    this.styles = new Uint8Array(length);
    this.graphemes = new Uint16Array(length);
    this.fg = new Uint32Array(length);
    this.bg = new Uint32Array(length);
    this.ul = new Uint32Array(length);
  }

  update(
    bytes: Uint8Array,
    glyphs: readonly GhosttyGpuGlyph[],
    start: number,
    length: number,
  ): void {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    let wideTail = false;
    for (let index = start; index < start + length; index++) {
      const at = index * 16;
      const packed = view.getUint32(at, true);
      const glyph = glyphs[(packed & 0x00ff_ffff) - 1];
      const style = packed >>> 24;
      let flags = 0;
      if (glyph && glyph.style & 1) flags |= CellFlags.BOLD;
      if (glyph && glyph.style & 2) flags |= CellFlags.ITALIC;
      if (style & 7) flags |= CellFlags.UNDERLINE;
      if (style & 8) flags |= CellFlags.STRIKETHROUGH;
      if (style & 32) flags |= CellFlags.BLINK;
      if (bytes[at + 7] < 255) flags |= CellFlags.FAINT;
      const wideLead = (style & 64) !== 0;
      const codepoint = glyph?.text.codePointAt(0) ?? 0;
      this.codepoints[index] = codepoint;
      this.graphemes[index] = Number(
        (glyph?.text.length ?? 0) > (codepoint > 0xffff ? 2 : 1),
      );
      this.cellFlags[index] = flags;
      this.widths[index] = wideTail ? 0 : wideLead ? 2 : 1;
      wideTail = wideLead;
      this.styles[index] = style;
      this.fg[index] = packedRgb(bytes, at + 4);
      this.bg[index] = packedRgb(bytes, at + 8);
      this.ul[index] = packedRgb(bytes, at + 12);
    }
  }

  codepoint(index: number): number {
    return this.codepoints[index];
  }
  flags(index: number): number {
    return this.cellFlags[index];
  }
  width(index: number): number {
    return this.widths[index];
  }
  graphemeLength(index: number): number {
    return this.graphemes[index];
  }
  underlineStyle(index: number): number {
    return this.styles[index] & 7;
  }
  underlineColorPacked(index: number): number {
    return this.ul[index];
  }
  overline(index: number): boolean {
    return (this.styles[index] & 16) !== 0;
  }
  foreground(index: number): Rgb {
    return rgb(this.fg[index]);
  }
  foregroundPacked(index: number): number {
    return this.fg[index];
  }
  background(index: number): Rgb {
    return rgb(this.bg[index]);
  }
  backgroundPacked(index: number): number {
    return this.bg[index];
  }

  packed(): Uint8Array {
    const bytes = new Uint8Array(this.length * 16);
    const view = new DataView(bytes.buffer);
    for (let index = 0; index < this.length; index++) {
      const at = index * 16;
      view.setUint32(at, this.codepoint(index), true);
      bytes.set(this.foreground(index), at + 4);
      bytes.set(this.background(index), at + 7);
      bytes[at + 10] = this.flags(index);
      bytes[at + 11] = this.width(index);
      bytes[at + 14] = this.graphemeLength(index);
    }
    return bytes;
  }
}

function rgb(value: number): Rgb {
  return [value >>> 16, (value >>> 8) & 0xff, value & 0xff];
}

function packedRgb(bytes: Uint8Array, at: number): number {
  return (bytes[at] << 16) | (bytes[at + 1] << 8) | bytes[at + 2];
}
