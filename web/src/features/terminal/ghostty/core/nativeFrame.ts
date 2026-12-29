/// <reference lib="es2021.weakref" />

import type { TerminalCursor } from "@/features/terminal/backend/contracts";
import type {
  GhosttyGpuGlyph,
  GhosttySearchStatus,
  GhosttySearchViewportSpan,
  TerminalBufferSelection,
} from "@/features/terminal/ghostty/GhosttyTerminalModel";
import type { GhosttyTerminalEvent } from "@terax/ghostty-core/protocol";

const HEADER_BYTES = 42;
export const ROW_SPACE_BOUNDS = 1 << 3;
const MAX_FRAME_BYTES = 116 * 1024 * 1024;
const MAX_RETAINED_PACKET_BYTES = 512 * 1024;
const EMPTY_GLYPHS: readonly GhosttyGpuGlyph[] = [];
const EMPTY_LINKS: readonly (readonly [number, string])[] = [];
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

export type TerminalBitmap = {
  width: number;
  height: number;
  pixels: Uint8Array<ArrayBuffer>;
};
export type TerminalImages = {
  bitmaps: Map<number, TerminalBitmap>;
  placements: number[][];
};

export type NativeFrame = {
  images?: TerminalImages & { live: Set<number> };
  cols: number;
  rows: number;
  epoch: number;
  full: boolean;
  linksReset: boolean;
  cursor: TerminalCursor;
  blinkingCells: number;
  glyphs: readonly GhosttyGpuGlyph[];
  links: readonly (readonly [number, string])[];
  /** Packet bytes are borrowed only until the receive callback returns. */
  bytes: Uint8Array;
  data: DataView;
  rowOffset: number;
  rowCount: number;
  metadata: NativeFrameMetadata | null;
};

// Reuse a recent allocation across pane switches without pinning packet memory
// for an inactive receiver.
let sparePacket: WeakRef<Uint8Array<ArrayBuffer>> | undefined;

export class NativeFrameReceiver {
  private readonly header = new Uint8Array(4);
  private packet: Uint8Array<ArrayBuffer> | null = null;
  private length = 0;
  private used = 0;
  private paneVisible = true;

  constructor(private readonly apply: (frame: NativeFrame) => void) {}

  setPaneVisible(visible: boolean): void {
    this.paneVisible = visible;
    if (!visible) this.reset();
  }

  reset(): void {
    if (this.packet && this.packet.length <= MAX_RETAINED_PACKET_BYTES)
      sparePacket = new WeakRef(this.packet);
    this.packet = null;
    this.length = 0;
    this.used = 0;
  }

  receive(bytes: Uint8Array): boolean {
    if (!this.paneVisible) return false;
    let applied = false;
    let offset = 0;
    while (offset < bytes.length) {
      if (!this.length) {
        if (this.used === 0 && bytes.length - offset >= 4) {
          const length = frameLength(bytes, offset);
          if (length <= bytes.length - offset) {
            const frame =
              offset === 0 && length === bytes.length
                ? bytes
                : bytes.subarray(offset, offset + length);
            this.apply(decodeNativeFrame(frame));
            applied = true;
            offset += length;
            continue;
          }
          this.length = length;
        } else {
          const count = Math.min(bytes.length - offset, 4 - this.used);
          this.header.set(bytes.subarray(offset, offset + count), this.used);
          this.used += count;
          offset += count;
          if (this.used < 4) break;
          this.length = frameLength(this.header, 0);
        }
        if (!this.packet || this.packet.length < this.length) {
          const capacity = Math.min(
            MAX_RETAINED_PACKET_BYTES,
            Math.max(128 * 1024, (this.packet?.length ?? 0) * 2),
          );
          const spare = sparePacket?.deref();
          if (spare && spare.length >= this.length) {
            sparePacket = undefined;
            this.packet = spare;
          } else {
            this.packet = new Uint8Array(Math.max(this.length, capacity));
          }
        }
        if (this.used) this.packet.set(this.header);
      }
      const packet = this.packet;
      if (!packet) throw new Error("Missing native terminal packet");
      const count = Math.min(bytes.length - offset, this.length - this.used);
      if (count !== 0) {
        packet.set(
          offset === 0 && count === bytes.length
            ? bytes
            : bytes.subarray(offset, offset + count),
          this.used,
        );
        this.used += count;
        offset += count;
      }
      if (this.used === this.length) {
        const length = this.length;
        this.length = 0;
        this.used = 0;
        if (packet.length > MAX_RETAINED_PACKET_BYTES) this.packet = null;
        this.apply(decodeNativeFrame(packet.subarray(0, length)));
        applied = true;
      }
    }
    return applied;
  }
}

function frameLength(bytes: Uint8Array, offset: number): number {
  const length =
    bytes[offset] +
    bytes[offset + 1] * 256 +
    bytes[offset + 2] * 65536 +
    bytes[offset + 3] * 16777216;
  if (length < HEADER_BYTES || length > MAX_FRAME_BYTES)
    throw new Error("Invalid native terminal frame length");
  return length;
}

export function decodeNativeFrame(bytes: Uint8Array): NativeFrame {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 0;
  function skip(length: number): number {
    if (length > bytes.length - at)
      throw new Error("Truncated native terminal frame");
    const start = at;
    at += length;
    return start;
  }
  function u8(): number {
    return bytes[skip(1)];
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
  const length = u32();
  const magic = u32();
  if (length !== bytes.length || (magic !== 0x01545654 && magic !== 0x02545654))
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
  const glyphs: GhosttyGpuGlyph[] | null = glyphCount ? [] : null;
  for (let index = 0; index < glyphCount; index++) {
    const id = u32();
    const style = u32();
    const length = u32();
    let text = "";
    for (let cp = 0; cp < length; cp++) text += String.fromCodePoint(u32());
    glyphs?.push({ id, style, text });
  }
  const links: [number, string][] | null = linkCount ? [] : null;
  for (let index = 0; index < linkCount; index++) {
    const id = u32();
    const length = u32();
    const start = skip(length);
    links?.push([id, decoder.decode(bytes.subarray(start, at))]);
  }
  const rowOffset = at;
  let previous = -1;
  for (let row = 0; row < rowCount; row++) {
    const index = u16();
    if (index <= previous || index >= rows)
      throw new Error("Invalid native terminal row");
    previous = index;
    const rowFlags = u16();
    skip(4 + cols * 16); // Selection and packed cells.
    const count = u16();
    for (let link = 0; link < count; link++) {
      if (u16() >= cols) throw new Error("Invalid native terminal link");
      skip(4);
    }
    if (rowFlags & ROW_SPACE_BOUNDS) {
      const first = u16();
      const end = u16();
      if (magic !== 0x02545654 || first >= end || end > cols)
        throw new Error("Invalid native terminal space bounds");
    }
  }
  let images: NativeFrame["images"];
  if (flags & 4) {
    const bitmaps = new Map<number, TerminalBitmap>();
    for (let n = u32(); n > 0; n--) {
      const id = u32(),
        width = u32(),
        height = u32(),
        length = u32();
      if (
        width > 8192 ||
        height > 8192 ||
        ![1, 2, 3, 4].includes(length / (width * height))
      )
        throw new Error("Invalid terminal bitmap");
      const start = skip(length);
      // The receiver reuses its packet immediately after this callback.
      bitmaps.set(id, { width, height, pixels: bytes.slice(start, at) });
    }
    const live = new Set<number>();
    for (let n = u32(); n > 0; n--) live.add(u32());
    const placements: number[][] = [];
    for (let n = u32(); n > 0; n--) {
      const quad = Array.from({ length: 12 }, u32);
      quad[2] |= 0;
      quad[3] |= 0;
      placements.push(quad);
    }
    images = { bitmaps, live, placements };
  }
  let metadata: NativeFrameMetadata | null = null;
  if (at < bytes.length) {
    const length = u32();
    const start = skip(length);
    metadata = JSON.parse(metadataDecoder.decode(bytes.subarray(start, at)));
  }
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
    glyphs: glyphs ?? EMPTY_GLYPHS,
    links: links ?? EMPTY_LINKS,
    bytes,
    data: view,
    rowOffset,
    rowCount,
    images,
    metadata,
  };
}
