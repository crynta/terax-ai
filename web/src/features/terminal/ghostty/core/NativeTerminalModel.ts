import type {
  TerminalCursor,
  TerminalDamage,
  TerminalRowRange,
} from "@/features/terminal/backend/contracts";
import type {
  GhosttyGpuFrame,
  GhosttyGpuFrameOptions,
  GhosttyGpuGlyph,
  GhosttyRenderFormat,
  GhosttySearchStatus,
  GhosttyTerminalModelApi,
  GhosttyTerminalModelOptions,
  TerminalBufferPoint,
  TerminalBufferSelection,
} from "@/features/terminal/ghostty/GhosttyTerminalModel";
import type { NativeInput } from "@/features/terminal/ghostty/input/nativeInput";
import { NativeCellView } from "./nativeCells";
import {
  type NativeFrame,
  type NativeFrameMetadata,
  ROW_SPACE_BOUNDS,
} from "./nativeFrame";

type Intent = { kind: string; [key: string]: unknown };
const NO_DAMAGE: TerminalDamage = { kind: "none" };
const FULL_DAMAGE: TerminalDamage = { kind: "full" };
const NO_RANGES: readonly TerminalRowRange[] = [];
const NO_GLYPHS: readonly GhosttyGpuGlyph[] = [];
const OVERLAY_DAMAGE: TerminalDamage = { kind: "rows", ranges: NO_RANGES };
const EMPTY_INPUT = new Uint8Array(0);
const NATIVE_LITTLE_ENDIAN = new Uint8Array(Uint32Array.of(1).buffer)[0] === 1;
// Bit 2 comes from the wire. Share the existing per-row damage byte so a
// spacer survives presentation without adding storage to every native grid.
const ROW_SPACER_HEAD = 1 << 2;
const ROW_DIRTY = 1 << 7;
const EMPTY_CURSOR: TerminalCursor = {
  x: 0,
  y: 0,
  visible: false,
  blinking: false,
  style: "block",
};
const EMPTY_SEARCH: GhosttySearchStatus = {
  active: false,
  pending: false,
  complete: true,
  generation: 0,
  totalMatches: 0,
  selectedIndex: -1,
};

class NativeGrid {
  readonly cells: Uint8Array<ArrayBuffer>;
  readonly cellData: DataView<ArrayBuffer>;
  readonly cellWords: Uint32Array<ArrayBuffer>;
  readonly linkIds: Uint32Array<ArrayBuffer>;
  readonly wrapped: Uint8Array<ArrayBuffer>;
  readonly rowState: Uint8Array<ArrayBuffer>;
  // Only grids that receive space extents need this copy metadata.
  spaces: Uint16Array<ArrayBuffer> | null = null;

  constructor(
    readonly size: number,
    readonly rows: number,
  ) {
    const data = new ArrayBuffer(size * 20 + rows * 2);
    this.cells = new Uint8Array(data, 0, size * 16);
    this.cellData = new DataView(data, 0, size * 16);
    this.cellWords = new Uint32Array(data, 0, size * 4);
    this.linkIds = new Uint32Array(data, size * 16, size);
    this.wrapped = new Uint8Array(data, size * 20, rows);
    this.rowState = new Uint8Array(data, size * 20 + rows, rows);
  }
}

const EMPTY_GRID = new NativeGrid(0, 0);
// One full-width and two split grids can survive a tab switch while still
// letting collection reclaim every hidden grid.
const spareGrids: WeakRef<NativeGrid>[] = [];

function takeGrid(size: number, rows: number): NativeGrid {
  for (let index = spareGrids.length - 1; index >= 0; index--) {
    const grid = spareGrids[index].deref();
    if (!grid) spareGrids.splice(index, 1);
    else if (grid.size === size && grid.rows === rows) {
      spareGrids.splice(index, 1);
      grid.rowState.fill(0);
      grid.spaces?.fill(0);
      return grid;
    }
  }
  return new NativeGrid(size, rows);
}

export class NativeTerminalModel implements GhosttyTerminalModelApi {
  readonly backend;
  cols: number;
  rows: number;

  private readonly listeners = new Set<() => void>();
  private frame: Pick<
    NativeFrame,
    "rows" | "cols" | "epoch" | "cursor" | "blinkingCells"
  > | null = null;
  private metadata: NativeFrameMetadata | null = null;
  private markerIndex = new Map<number, { line: number; column: number }>();
  private cachedModes = {
    alternateScreen: false,
    bracketedPaste: false,
    focusReporting: false,
    mouseTracking: false,
    synchronizedOutput: false,
  };
  private modeSet = new Set<number>();
  private ansiModeSet = new Set<number>();
  private grid = EMPTY_GRID;
  private firstDirty = Infinity;
  private lastDirty = -1;
  private readonly glyphs: GhosttyGpuGlyph[] = [];
  private readonly links = new Map<number, string>();
  private glyphStart = 0;
  private full = true;
  private renderDirty = true;
  private format: GhosttyRenderFormat = "gpu";
  private soa: NativeCellView | null = null;
  private contentRevision = 0;
  private disposed = false;
  private paneVisible = true;
  private awaitingReset = false;
  private selection: TerminalBufferSelection | null = null;
  private selectionSeq = 0;
  private lastEventSeq = 0;
  private searchGeneration = 0;
  private fittedSize: [number, number, number, number] | null = null;
  private query = "";
  private blockMatch: { line: number; col: number; len: number } | null = null;

  constructor(
    private readonly options: GhosttyTerminalModelOptions,
    private readonly send: (intent: Intent) => boolean,
    private readonly read: (intent: Intent) => Promise<string | null>,
    readonly nativeInput: (input: NativeInput) => boolean,
    private readonly resizePty: (
      cols: number,
      rows: number,
      width: number,
      height: number,
    ) => void,
  ) {
    this.backend = options.backend;
    this.cols = options.cols;
    this.rows = options.rows;
    const limit = options.config?.scrollbackLimit;
    if (limit !== undefined)
      this.send({ kind: "scrollback", lines: Math.max(0, Math.floor(limit)) });
  }

  apply(frame: NativeFrame): void {
    if (this.disposed) return;
    if (!this.paneVisible || this.awaitingReset) {
      this.applyMetadata(frame.metadata);
      return;
    }
    const old = this.frame;
    const resized = !old || old.rows !== frame.rows || old.cols !== frame.cols;
    const epochChanged = old?.epoch !== frame.epoch;
    if ((resized || epochChanged) && !frame.full)
      throw new Error("Native terminal requires a full frame after a reset");
    const size = frame.cols * frame.rows;
    if (size > 256 * 1024)
      throw new Error("Native terminal viewport is too large");
    const cursor = frame.cursor;
    const prior = old?.cursor ?? EMPTY_CURSOR;
    if (
      !frame.rowCount &&
      !frame.linksReset &&
      !frame.glyphs.length &&
      !frame.links.length &&
      !frame.metadata &&
      old?.blinkingCells === frame.blinkingCells &&
      cursor.x === prior.x &&
      cursor.y === prior.y &&
      cursor.visible === prior.visible &&
      cursor.blinking === prior.blinking &&
      cursor.style === prior.style &&
      !epochChanged &&
      !resized
    )
      return;
    if (frame.full) this.full = true;
    if (epochChanged || frame.glyphs[0]?.id === 1) {
      this.glyphs.length = 0;
      this.glyphStart = 0;
    }
    for (const glyph of frame.glyphs) {
      if (glyph.id !== this.glyphs.length + 1)
        throw new Error("Native terminal glyph ids are out of order");
      this.glyphs.push(glyph);
    }
    if (resized) {
      this.grid = takeGrid(size, frame.rows);
      this.soa = null;
      this.firstDirty = Infinity;
      this.lastDirty = -1;
    }
    if (frame.linksReset) {
      this.links.clear();
      this.grid.linkIds.fill(0);
    }
    for (const [id, uri] of frame.links) this.links.set(id, uri);
    const { bytes, data, rowCount } = frame;
    const rowBytes = frame.cols * 16;
    let offset = frame.rowOffset;
    // A few bulk copies are faster for small deltas. Many-row frames copy
    // words directly to keep the number of transient row views bounded.
    const bulk = rowCount <= 4;
    const { cells, cellWords, linkIds, wrapped, rowState } = this.grid;
    for (let row = 0; row < rowCount; row++) {
      const index = data.getUint16(offset, true);
      const start = index * frame.cols;
      const flags = data.getUint16(offset + 2, true);
      wrapped[index] = flags & 1;
      rowState[index] = ROW_DIRTY | (flags & ROW_SPACER_HEAD);
      offset += 8;
      const end = offset + rowBytes;
      if (bulk) {
        cells.set(bytes.subarray(offset, end), start * 16);
        offset = end;
      } else {
        let word = start * 4;
        for (; offset < end; offset += 16, word += 4) {
          cellWords[word] = data.getUint32(offset, NATIVE_LITTLE_ENDIAN);
          cellWords[word + 1] = data.getUint32(
            offset + 4,
            NATIVE_LITTLE_ENDIAN,
          );
          cellWords[word + 2] = data.getUint32(
            offset + 8,
            NATIVE_LITTLE_ENDIAN,
          );
          cellWords[word + 3] = data.getUint32(
            offset + 12,
            NATIVE_LITTLE_ENDIAN,
          );
        }
      }
      linkIds.fill(0, start, start + frame.cols);
      const linkCount = data.getUint16(offset, true);
      offset += 2;
      for (let link = 0; link < linkCount; link++) {
        const column = data.getUint16(offset, true);
        linkIds[start + column] = data.getUint32(offset + 2, true);
        offset += 6;
      }
      if (flags & ROW_SPACE_BOUNDS) {
        this.grid.spaces ??= new Uint16Array(frame.rows * 2);
        const spaces = this.grid.spaces;
        spaces[index * 2] = data.getUint16(offset, true);
        spaces[index * 2 + 1] = data.getUint16(offset + 2, true);
        offset += 4;
      } else if (this.grid.spaces) {
        this.grid.spaces[index * 2] = 0;
        this.grid.spaces[index * 2 + 1] = 0;
      }
      this.firstDirty = Math.min(this.firstDirty, index);
      this.lastDirty = Math.max(this.lastDirty, index);
      this.soa?.update(this.grid, this.glyphs, start, frame.cols);
    }
    this.frame = {
      cols: frame.cols,
      rows: frame.rows,
      cursor,
      epoch: frame.epoch,
      blinkingCells: frame.blinkingCells,
    };
    this.applyMetadata(frame.metadata);
    if (rowCount || frame.linksReset) this.contentRevision++;
    for (const listener of this.listeners) listener();
  }

  private applyMetadata(metadata: NativeFrameMetadata | null): void {
    if (metadata) {
      this.metadata = {
        ...metadata,
        events: undefined,
        searchMatches:
          this.paneVisible && !this.awaitingReset
            ? metadata.searchMatches
            : undefined,
      };
      this.modeSet.clear();
      if (metadata.modes) {
        for (const m of metadata.modes) this.modeSet.add(m);
      }
      this.ansiModeSet.clear();
      if (metadata.ansiModes) {
        for (const m of metadata.ansiModes) this.ansiModeSet.add(m);
      }
      this.cachedModes = {
        alternateScreen:
          this.modeSet.has(47) ||
          this.modeSet.has(1047) ||
          this.modeSet.has(1049),
        bracketedPaste: this.modeSet.has(2004),
        focusReporting: this.modeSet.has(1004),
        mouseTracking:
          this.modeSet.has(9) ||
          this.modeSet.has(1000) ||
          this.modeSet.has(1002) ||
          this.modeSet.has(1003),
        synchronizedOutput: this.modeSet.has(2026),
      };
      this.markerIndex.clear();
      if (metadata.markers) {
        for (const marker of metadata.markers) {
          this.markerIndex.set(marker.id, marker);
        }
      }
      if (
        metadata.selection !== undefined &&
        (metadata.selectionSeq ?? 0) >= this.selectionSeq
      )
        this.selection = metadata.selection;
      this.searchGeneration = Math.max(
        this.searchGeneration,
        metadata.search?.generation ?? 0,
      );
    }
    const events = metadata?.events;
    const eventStart = metadata?.eventStart;
    if (events) {
      for (const [index, event] of events.entries()) {
        if (eventStart !== undefined) {
          const seq = eventStart + index;
          if (seq <= this.lastEventSeq) continue;
          this.lastEventSeq = seq;
        }
        this.options.onEvent?.(event);
      }
    }
  }

  setPaneVisible(visible: boolean): boolean {
    if (visible === this.paneVisible) return false;
    this.paneVisible = visible;
    if (!visible) this.resetPresentation();
    return true;
  }

  write(_bytes: Uint8Array): void {}
  resize(cols: number, rows: number): void {
    this.cols = cols;
    this.rows = rows;
  }

  renderFormat(): GhosttyRenderFormat {
    return this.format;
  }
  consumeGpuFrame(options: GhosttyGpuFrameOptions = {}): GhosttyGpuFrame {
    this.format = "gpu";
    this.soa = null;
    const fullDamage = this.full || options.resync === true;
    const dirtyRanges = this.ranges(fullDamage);
    const damage = this.takeDamage(fullDamage, dirtyRanges);
    const firstGlyph = fullDamage ? 0 : this.glyphStart;
    const newGlyphs =
      firstGlyph < this.glyphs.length
        ? this.glyphs.slice(firstGlyph)
        : NO_GLYPHS;
    this.glyphStart = this.glyphs.length;
    return {
      rows: this.rows,
      cols: this.cols,
      epoch: this.frame?.epoch ?? 0,
      cells: this.grid.cells,
      blinkingCells: this.frame?.blinkingCells ?? 0,
      fullDamage,
      dirtyRanges,
      damage,
      newGlyphs,
      glyphCount: this.glyphs.length,
    };
  }

  consumeDamage(): TerminalDamage {
    this.format = "soa";
    return this.takeDamage(this.full, this.ranges(this.full));
  }

  private ranges(full: boolean): readonly TerminalRowRange[] {
    if (full) return [{ start: 0, end: this.rows - 1 }];
    if (this.firstDirty > this.lastDirty) return NO_RANGES;
    const ranges: { start: number; end: number }[] = [];
    for (let row = this.firstDirty; row <= this.lastDirty; row++) {
      if (!(this.grid.rowState[row] & ROW_DIRTY)) continue;
      const previous = ranges[ranges.length - 1];
      if (previous && previous.end + 1 === row) previous.end = row;
      else ranges.push({ start: row, end: row });
    }
    return ranges;
  }

  private takeDamage(
    full: boolean,
    ranges: readonly TerminalRowRange[],
  ): TerminalDamage {
    this.full = false;
    for (let row = this.firstDirty; row <= this.lastDirty; row++)
      this.grid.rowState[row] &= ~ROW_DIRTY;
    this.firstDirty = Infinity;
    this.lastDirty = -1;
    const damage = full
      ? FULL_DAMAGE
      : ranges.length
        ? { kind: "rows" as const, ranges }
        : this.renderDirty
          ? OVERLAY_DAMAGE
          : NO_DAMAGE;
    this.renderDirty = false;
    return damage;
  }

  viewport() {
    const view = this.renderCells();
    return {
      bytes: view.packed(),
      cellCount: view.length,
      cellStride: 16,
      cols: this.cols,
      rows: this.rows,
    };
  }

  renderCells(): NativeCellView {
    this.format = "soa";
    if (!this.soa) {
      const count = this.grid.cells.length / 16;
      this.soa = new NativeCellView(count);
      this.soa.update(this.grid, this.glyphs, 0, count);
    }
    return this.soa;
  }

  cursor(): TerminalCursor {
    return this.frame?.cursor ?? EMPTY_CURSOR;
  }

  modes() {
    return this.cachedModes;
  }
  mode(mode: number, ansi = false): boolean {
    return (ansi ? this.ansiModeSet : this.modeSet).has(mode);
  }
  kittyKeyboardFlags(): number {
    return this.metadata?.kittyFlags ?? 0;
  }
  presentationSuppressed(): boolean {
    return this.deferPresentation();
  }
  deferPresentation(): boolean {
    return this.frame?.cols !== this.cols || this.frame?.rows !== this.rows;
  }

  releasePresentationResources(): void {
    this.soa = null;
  }
  resetPresentation(): void {
    this.awaitingReset = !this.paneVisible;
    this.soa = null;
    this.frame = null;
    if (this.grid !== EMPTY_GRID) {
      if (spareGrids.length === 3) spareGrids.shift();
      spareGrids.push(new WeakRef(this.grid));
    }
    if (this.metadata) delete this.metadata.searchMatches;
    this.grid = EMPTY_GRID;
    this.firstDirty = Infinity;
    this.lastDirty = -1;
    this.glyphs.length = 0;
    this.links.clear();
  }
  compactPresentationResources(): void {
    this.soa = null;
  }
  setColors(): boolean {
    return false;
  }
  setPixelSize(widthPx: number, heightPx: number): void {
    const size = [
      this.cols,
      this.rows,
      Math.min(65535, widthPx),
      Math.min(65535, heightPx),
    ] as const;
    if (this.fittedSize?.every((value, index) => value === size[index])) return;
    this.fittedSize = [...size];
    this.resizePty(...size);
  }
  setCursorOptions(style: TerminalCursor["style"], blinking: boolean): void {
    this.send({ kind: "cursor", style, blinking });
  }
  setSearchQuery(query: string): GhosttySearchStatus {
    if (query !== this.query && this.send({ kind: "search", query })) {
      this.query = query;
      this.searchGeneration++;
    }
    return this.stepSearch();
  }
  clearSearch(): void {
    this.setSearchQuery("");
  }
  stepSearch(): GhosttySearchStatus {
    const status = this.metadata?.search ?? EMPTY_SEARCH;
    if (status.generation >= this.searchGeneration) return status;
    return {
      ...EMPTY_SEARCH,
      active: this.query !== "",
      pending: this.query !== "",
      complete: this.query === "",
      generation: this.searchGeneration,
    };
  }
  selectSearchMatch(direction: "next" | "previous"): GhosttySearchStatus {
    this.send({ kind: "searchSelect", direction });
    return this.stepSearch();
  }
  searchViewportMatches() {
    const block = this.blockMatch;
    if (!block)
      return this.stepSearch().generation === this.metadata?.search?.generation
        ? (this.metadata?.searchMatches ?? [])
        : [];
    const row = block.line - this.viewportOriginLine();
    if (row < 0 || row >= this.rows) return [];
    return [
      {
        row,
        startColumn: block.col,
        endColumn: block.col + block.len,
        selected: true,
      },
    ];
  }
  blockSearchActive(): boolean {
    return this.blockMatch !== null;
  }
  setBlockSearchMatch(
    match: { line: number; col: number; len: number } | null,
  ): void {
    this.blockMatch = match;
    this.renderDirty = true;
    for (const listener of this.listeners) listener();
  }
  scrollPosition() {
    return {
      offset: this.metadata?.offset ?? 0,
      history: this.metadata?.history ?? 0,
    };
  }
  scrollBy(lines: number): boolean {
    lines = Math.trunc(lines);
    if (!Number.isFinite(lines) || lines === 0 || this.modes().alternateScreen)
      return false;
    this.send({ kind: "scrollBy", lines });
    return true;
  }
  scrollTo(offset: number): boolean {
    if (!Number.isFinite(offset)) return false;
    const current = this.scrollPosition();
    const next = this.modes().alternateScreen
      ? 0
      : Math.max(0, Math.min(current.history, Math.round(offset)));
    if (current.offset === next) return false;
    this.send({ kind: "scrollTo", offset: next });
    return true;
  }
  scrollToBottom(): boolean {
    return this.scrollTo(0);
  }
  clear(): void {
    this.send({ kind: "clear" });
  }
  revision(): number {
    return this.contentRevision;
  }
  viewportOriginLine(): number {
    return this.metadata?.origin ?? 0;
  }
  bufferLineAtViewportRow(row: number): number {
    return this.viewportOriginLine() + row;
  }

  grapheme(row: number, column: number): string {
    const cols = this.frame?.cols ?? 0;
    if (
      row < 0 ||
      row >= (this.frame?.rows ?? 0) ||
      column < 0 ||
      column >= cols
    )
      return "";
    if (column === cols - 1 && this.grid.rowState[row] & ROW_SPACER_HEAD)
      return "";
    const index = row * cols + column;
    const data = this.grid.cellData;
    const glyph = data.getUint32(index * 16, true) & 0x00ff_ffff;
    if (glyph !== 0) return this.glyphs[glyph - 1]?.text ?? "";
    return column > 0 && this.wideGlyphAt(index - 1) ? "" : " ";
  }
  private wideGlyphAt(index: number): boolean {
    return (this.grid.cellData.getUint32(index * 16, true) & 0x4000_0000) !== 0;
  }
  readCellLine(line: number, omitWrapPadding = false): readonly string[] {
    const row = line - this.viewportOriginLine();
    if (row < 0 || row >= (this.frame?.rows ?? 0)) return [];
    // The spacer before a wrapped glyph is not part of the preceding word.
    // Link lookup still needs all columns at their original coordinates.
    let length = this.frame?.cols ?? 0;
    if (omitWrapPadding && this.grid.rowState[row] & ROW_SPACER_HEAD) length--;
    return Array.from({ length }, (_, col) => this.grapheme(row, col));
  }
  readText(maxLines: number): string {
    const rows = this.frame?.rows ?? 0;
    const origin = this.viewportOriginLine();
    const lines: string[] = [];
    for (let row = Math.max(0, rows - maxLines); row < rows; row++)
      lines.push(
        this.readCellLine(origin + row)
          .join("")
          .trimEnd(),
      );
    return lines.join("\n");
  }
  async readTextAsync(maxLines: number): Promise<string> {
    const lines = Math.max(1, Math.min(300, Math.trunc(maxLines)));
    return (await this.read({ kind: "tail", lines })) ?? this.readText(lines);
  }

  linkSource() {
    const origin = this.viewportOriginLine();
    return {
      cols: this.frame?.cols ?? 0,
      rows: this.frame?.rows ?? 0,
      origin,
      revision: this.revision(),
      cellCount: this.grid.linkIds.length,
      linkIds: this.grid.linkIds,
      rowWrapped: this.grid.wrapped,
      hyperlinkAt: (index: number) =>
        this.links.get(this.grid.linkIds[index]) ?? null,
      readLines: (first: number, last: number) => {
        const lines = new Map<number, { cells: readonly string[] }>();
        for (let line = first; line <= last; line++)
          lines.set(line, { cells: this.readCellLine(line) });
        return lines;
      },
    };
  }

  wordRangeAt(point: TerminalBufferPoint): { start: number; end: number } {
    const cells = this.readCellLine(point.line);
    const whitespace = (cell: string | undefined) => !cell?.trim();
    const space = whitespace(cells[point.column]);
    let start = point.column;
    let end = point.column;
    while (start > 0 && whitespace(cells[start - 1]) === space) start--;
    while (end + 1 < cells.length && whitespace(cells[end + 1]) === space)
      end++;
    return { start, end };
  }
  lineEndColumn(line: number): number {
    const cells = this.readCellLine(line);
    for (let col = cells.length - 1; col >= 0; col--)
      if (cells[col].trim() !== "") return col;
    return 0;
  }
  readTextRange(
    startLine: number,
    endLine: number,
    startCol = 0,
    endCol = this.cols - 1,
  ): string {
    return this.selectionText({
      anchor: { line: startLine, column: startCol },
      focus: { line: endLine, column: endCol },
      rectangular: false,
    });
  }
  selectionText(
    selection: TerminalBufferSelection,
    requireFullRange = false,
  ): string {
    let { anchor, focus } = selection;
    if (
      anchor.line > focus.line ||
      (anchor.line === focus.line && anchor.column > focus.column)
    )
      [anchor, focus] = [focus, anchor];
    const parts: string[] = [];
    let logicalRow = 0;
    const origin = this.viewportOriginLine();
    const cols = this.frame?.cols ?? 0;
    const start = Math.max(anchor.line, origin);
    const rows = this.frame?.rows ?? 0;
    let end = Math.min(focus.line, origin + rows - 1);
    // After shell exit only the viewport survives. Copy only complete selections.
    if (
      requireFullRange &&
      (start !== anchor.line ||
        end !== focus.line ||
        Math.min(anchor.column, focus.column) < 0 ||
        Math.max(anchor.column, focus.column) >= cols)
    )
      return "";
    // Ending on a spacer selects the wide glyph on the following row.
    // Include that row in normal formatting, even if the spacer row was blank.
    const lastRow = end - origin;
    if (
      !selection.rectangular &&
      end === focus.line &&
      focus.column === cols - 1 &&
      this.grid.rowState[lastRow] & ROW_SPACER_HEAD
    ) {
      if (
        lastRow + 1 < rows &&
        this.grid.wrapped[lastRow + 1] &&
        this.wideGlyphAt((lastRow + 1) * cols) &&
        this.grapheme(lastRow + 1, 0)
      ) {
        end++;
        focus = { line: end, column: 0 };
      } else if (requireFullRange) return "";
    }
    for (let line = start; line <= end; line++) {
      const first = selection.rectangular
        ? Math.min(anchor.column, focus.column)
        : line === anchor.line
          ? anchor.column
          : 0;
      const last = selection.rectangular
        ? Math.max(anchor.column, focus.column)
        : line === focus.line
          ? focus.column
          : cols - 1;
      const row = line - origin;
      // Starting on a spacer skips straight to the next physical row.
      if (
        !selection.rectangular &&
        first === cols - 1 &&
        this.grid.rowState[row] & ROW_SPACER_HEAD
      )
        continue;
      // Starting on the trailing cell still selects the complete glyph.
      const from =
        first > 0 && first < cols && this.wideGlyphAt(row * cols + first - 1)
          ? first - 1
          : first;
      // Only scan the selected cells. A typed ASCII space and an unused
      // cell paint the same, but only the former keeps a final blank line.
      let text = "";
      const spaces = this.grid.spaces;
      let hasText =
        spaces !== null &&
        from < spaces[row * 2 + 1] &&
        last >= spaces[row * 2];
      for (let col = Math.max(0, from); col <= last && col < cols; col++) {
        const glyph = this.grapheme(row, col);
        if (!glyph) continue;
        text += glyph;
        if (glyph !== " ") hasText = true;
      }
      if (selection.rectangular) {
        parts.push(text);
      } else if (hasText) {
        // Join soft wraps before trimming. Keep gaps between lines, but
        // don't append a newline for unused cells below the last text.
        parts[logicalRow] = (parts[logicalRow] ?? "") + text;
        if (!this.grid.wrapped[row + 1]) logicalRow++;
      } else {
        logicalRow++;
      }
    }
    return parts.map(trimAsciiPadding).join("\n");
  }
  async selectionTextAsync(
    selection: TerminalBufferSelection,
  ): Promise<string> {
    const revision = this.contentRevision;
    const origin = this.viewportOriginLine();
    const text = await this.read({ kind: "text", ...selection });
    if (text !== null) return text;
    // A resize can change the grid before its replacement frame arrives.
    if (
      this.frame?.cols !== this.cols ||
      this.frame.rows !== this.rows ||
      revision !== this.contentRevision ||
      origin !== this.viewportOriginLine()
    )
      return "";
    return this.selectionText(selection, true);
  }
  async readCellLinesAsync(
    first: number,
    last: number,
  ): Promise<readonly (readonly string[])[]> {
    const result = await this.read({ kind: "lines", first, last });
    return result ? (JSON.parse(result) as string[][]) : [];
  }
  readBlockTextAsync(
    startMarker: number,
    endMarker: number | null,
  ): Promise<string | null> {
    return this.read({ kind: "markerText", startMarker, endMarker });
  }
  enableSemanticMarkers(enabled: boolean): void {
    this.send({ kind: "markers", enabled });
  }
  semanticMarkerLine(id: number): number | null {
    return this.markerIndex.get(id)?.line ?? null;
  }
  semanticMarkerColumn(id: number): number | null {
    return this.markerIndex.get(id)?.column ?? null;
  }
  bufferCursorLine(): number {
    return (
      this.metadata?.cursorLine ?? this.bufferLineAtViewportRow(this.cursor().y)
    );
  }
  bufferCursorColumn(): number {
    return this.metadata?.cursorColumn ?? this.cursor().x;
  }
  setSelection(selection: TerminalBufferSelection | null): void {
    const seq = this.selectionSeq + 1;
    if (this.send({ kind: "selection", selection, seq })) {
      this.selection = selection;
      this.selectionSeq = seq;
    }
  }
  trackedSelection(): TerminalBufferSelection | null {
    return this.selection;
  }
  encodeKey(): Uint8Array {
    return EMPTY_INPUT;
  }
  setReplySink(): void {}

  subscribeDamage(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }
  diagnostics() {
    return {
      backend: this.backend,
      cols: this.cols,
      rows: this.rows,
      disposed: this.disposed,
      scrollbackLines: this.scrollPosition().history,
    };
  }
  isDisposed(): boolean {
    return this.disposed;
  }
  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.resetPresentation();
    this.soa = null;
    this.listeners.clear();
    this.metadata = null;
  }
}

// libghostty strips U+0020 only. Other spaces belong to the copied text.
function trimAsciiPadding(text: string): string {
  let end = text.length;
  while (text[end - 1] === " ") end--;
  return text.slice(0, end);
}
