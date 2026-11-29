import type { TerminalCursor } from "@/modules/terminal/backend/contracts";
import type {
  GhosttyGpuGlyph,
  GhosttySearchStatus,
  GhosttySearchViewportSpan,
  TerminalBufferSelection,
} from "@/modules/terminal/ghostty/GhosttyTerminalModel";
import type { GhosttyTerminalEvent } from "@terax/ghostty-core/protocol";

const HEADER_BYTES = 42;
const MAX_FRAME_BYTES = 12 * 1024 * 1024;
const decoder = new TextDecoder("utf-8");
const metadataDecoder = new TextDecoder("utf-8", { fatal: true });

export type NativeFrameMetadata = {
  modes: number[];
  ansiModes?: number[];
  kittyFlags: number;
  offset: number;
  history: number;
  origin: number;
  eventStart?: number;
  events?: GhosttyTerminalEvent[];
  markers?: { id: number; line: number; column: number }[];
  cursorLine?: number;
  cursorColumn?: number;
  selection?: TerminalBufferSelection | null;
  selectionSeq?: number;
  search?: GhosttySearchStatus;
  searchMatches?: GhosttySearchViewportSpan[];
};

type Row = {
  index: number;
  wrapped: boolean;
  cells: Uint8Array;
  links: readonly (readonly [number, number])[];
};

export type NativeFrame = {
  cols: number;
  rows: number;
  epoch: number;
  full: boolean;
  linksReset: boolean;
  cursor: TerminalCursor;
  blinkingCells: number;
  glyphs: GhosttyGpuGlyph[];
  links: [number, string][];
  damaged: Row[];
  metadata: NativeFrameMetadata | null;
};

export class NativeFrameReceiver {
  private readonly header = new Uint8Array(4);
  private headerUsed = 0;
  private frame: Uint8Array<ArrayBuffer> | null = null;
  private used = 0;

  constructor(private readonly apply: (frame: NativeFrame) => void) {}

  reset(): void {
    this.frame = null;
    this.headerUsed = 0;
    this.used = 0;
  }

  receive(bytes: Uint8Array): boolean {
    let applied = false;
    while (bytes.length) {
      if (!this.frame) {
        if (this.headerUsed === 0 && bytes.length >= 4) {
          const length = frameLength(bytes);
          if (length <= bytes.length) {
            this.apply(decodeNativeFrame(bytes.subarray(0, length)));
            applied = true;
            bytes = bytes.subarray(length);
            continue;
          }
          this.frame = new Uint8Array(length);
        } else {
          const count = Math.min(bytes.length, 4 - this.headerUsed);
          this.header.set(bytes.subarray(0, count), this.headerUsed);
          this.headerUsed += count;
          bytes = bytes.subarray(count);
          if (this.headerUsed < 4) continue;
          this.frame = new Uint8Array(frameLength(this.header));
          this.frame.set(this.header);
          this.used = 4;
        }
      }
      const count = Math.min(bytes.length, this.frame.length - this.used);
      this.frame.set(bytes.subarray(0, count), this.used);
      this.used += count;
      bytes = bytes.subarray(count);
      if (this.used === this.frame.length) {
        const frame = this.frame;
        this.reset();
        this.apply(decodeNativeFrame(frame));
        applied = true;
      }
    }
    return applied;
  }
}

function frameLength(bytes: Uint8Array): number {
  const length = new DataView(
    bytes.buffer,
    bytes.byteOffset,
    bytes.byteLength,
  ).getUint32(0, true);
  if (length < HEADER_BYTES || length > MAX_FRAME_BYTES)
    throw new Error("Invalid native terminal frame length");
  return length;
}

export function decodeNativeFrame(bytes: Uint8Array): NativeFrame {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 0;
  function take(length: number): Uint8Array {
    if (length > bytes.length - at)
      throw new Error("Truncated native terminal frame");
    const start = at;
    at += length;
    return bytes.subarray(start, at);
  }
  function u8(): number {
    return take(1)[0];
  }
  function u16(): number {
    const value = view.getUint16(at, true);
    at += 2;
    return value;
  }
  function u32(): number {
    const value = view.getUint32(at, true);
    at += 4;
    return value;
  }
  if (u32() !== bytes.length || u32() !== 0x01545654)
    throw new Error("Invalid native terminal header");
  const flags = u16();
  const cols = u16();
  const rows = u16();
  const epoch = u32();
  const y = u16();
  const x = u16();
  const style = u8();
  const cursorFlags = u8();
  u32(); // Cursor colour comes from the shared renderer theme.
  const glyphCount = u32();
  const linkCount = u32();
  const rowCount = u16();
  const blinkingCells = u32();
  const full = (flags & 1) !== 0;
  if (
    cols === 0 ||
    rows === 0 ||
    rowCount > rows ||
    (full && rowCount !== rows)
  )
    throw new Error("Invalid native terminal dimensions");
  const glyphs: GhosttyGpuGlyph[] = [];
  for (let index = 0; index < glyphCount; index++) {
    const id = u32();
    const style = u32();
    const length = u32();
    let text = "";
    for (let cp = 0; cp < length; cp++) text += String.fromCodePoint(u32());
    glyphs.push({ id, style, text });
  }
  const links: [number, string][] = [];
  for (let index = 0; index < linkCount; index++) {
    const id = u32();
    links.push([id, decoder.decode(take(u32()))]);
  }
  const damaged: Row[] = [];
  let previous = -1;
  for (let row = 0; row < rowCount; row++) {
    const index = u16();
    if (index <= previous || index >= rows)
      throw new Error("Invalid native terminal row");
    previous = index;
    const flags = u16();
    u16(); // Selection start
    u16(); // Selection end
    const cells = take(cols * 16);
    const count = u16();
    const links: [number, number][] = [];
    for (let link = 0; link < count; link++) {
      const column = u16();
      if (column >= cols) throw new Error("Invalid native terminal link");
      links.push([column, u32()]);
    }
    damaged.push({ index, wrapped: (flags & 1) !== 0, cells, links });
  }
  const metadata =
    at < bytes.length
      ? (JSON.parse(metadataDecoder.decode(take(u32()))) as NativeFrameMetadata)
      : null;
  if (at !== bytes.length) throw new Error("Trailing native terminal bytes");
  return {
    cols,
    rows,
    epoch,
    full,
    linksReset: (flags & 2) !== 0,
    cursor: {
      x,
      y,
      visible: (cursorFlags & 1) !== 0,
      blinking: (cursorFlags & 2) !== 0,
      style: style === 1 ? "bar" : style === 2 ? "underline" : "block",
    },
    blinkingCells,
    glyphs,
    links,
    damaged,
    metadata,
  };
}
