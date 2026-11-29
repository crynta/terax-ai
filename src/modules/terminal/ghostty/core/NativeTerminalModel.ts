import type {
  TerminalCursor,
  TerminalDamage,
  TerminalRowRange,
} from "@/modules/terminal/backend/contracts";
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
} from "@/modules/terminal/ghostty/GhosttyTerminalModel";
import type { NativeInput } from "@/modules/terminal/ghostty/input/nativeInput";
import type { NativeFrame, NativeFrameMetadata } from "./nativeFrame";
import { NativeCellView } from "./nativeCells";

type Intent = { kind: string; [key: string]: unknown };
const NO_DAMAGE: TerminalDamage = { kind: "none" };
const FULL_DAMAGE: TerminalDamage = { kind: "full" };
const EMPTY_INPUT = new Uint8Array(0);
const EMPTY_SEARCH: GhosttySearchStatus = {
  active: false,
  pending: false,
  complete: true,
  generation: 0,
  totalMatches: 0,
  selectedIndex: -1,
};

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
  private cells = new Uint8Array(0);
  private cellData = new DataView(this.cells.buffer);
  private linkIds = new Uint32Array(0);
  private wrapped = new Uint8Array(0);
  private readonly glyphs: GhosttyGpuGlyph[] = [];
  private readonly links = new Map<number, string>();
  private readonly dirty = new Set<number>();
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
    if (resized) {
      this.cells = new Uint8Array(size * 16);
      this.cellData = new DataView(this.cells.buffer);
      this.linkIds = new Uint32Array(size);
      this.wrapped = new Uint8Array(frame.rows);
      this.soa = null;
      this.dirty.clear();
    }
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
    if (frame.linksReset) {
      this.links.clear();
      this.linkIds.fill(0);
    }
    for (const [id, uri] of frame.links) this.links.set(id, uri);
    for (const row of frame.damaged) {
      const start = row.index * frame.cols;
      this.cells.set(row.cells, start * 16);
      this.linkIds.fill(0, start, start + frame.cols);
      for (const [col, id] of row.links) this.linkIds[start + col] = id;
      this.wrapped[row.index] = Number(row.wrapped);
      this.dirty.add(row.index);
      this.soa?.update(this.cells, this.glyphs, start, frame.cols);
    }
    this.frame = {
      cols: frame.cols,
      rows: frame.rows,
      cursor: frame.cursor,
      epoch: frame.epoch,
      blinkingCells: frame.blinkingCells,
    };
    this.applyMetadata(frame.metadata);
    if (frame.damaged.length || frame.linksReset) this.contentRevision++;
    for (const listener of this.listeners) listener();
  }

  private applyMetadata(metadata: NativeFrameMetadata | null): void {
    if (metadata) {
      this.metadata = { ...metadata, events: undefined };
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
    const newGlyphs = this.glyphs.slice(fullDamage ? 0 : this.glyphStart);
    this.glyphStart = this.glyphs.length;
    return {
      rows: this.rows,
      cols: this.cols,
      epoch: this.frame?.epoch ?? 0,
      cells: this.cells,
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

  private ranges(full: boolean): TerminalRowRange[] {
    if (full) return [{ start: 0, end: this.rows - 1 }];
    const ranges: { start: number; end: number }[] = [];
    for (const row of [...this.dirty].sort((a, b) => a - b)) {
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
    this.dirty.clear();
    const damage = full
      ? FULL_DAMAGE
      : ranges.length || this.renderDirty
        ? { kind: "rows" as const, ranges }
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
      const count = this.cells.length / 16;
      this.soa = new NativeCellView(count);
      this.soa.update(this.cells, this.glyphs, 0, count);
    }
    return this.soa;
  }

  cursor(): TerminalCursor {
    return (
      this.frame?.cursor ?? {
        x: 0,
        y: 0,
        visible: false,
        blinking: false,
        style: "block",
      }
    );
  }

  modes() {
    return {
      alternateScreen: this.mode(47) || this.mode(1047) || this.mode(1049),
      bracketedPaste: this.mode(2004),
      focusReporting: this.mode(1004),
      mouseTracking: [9, 1000, 1002, 1003].some((mode) => this.mode(mode)),
      synchronizedOutput: this.mode(2026),
    };
  }
  mode(mode: number, ansi = false): boolean {
    return (
      (ansi ? this.metadata?.ansiModes : this.metadata?.modes)?.includes(
        mode,
      ) ?? false
    );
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
    this.cells = new Uint8Array(0);
    this.cellData = new DataView(this.cells.buffer);
    this.linkIds = new Uint32Array(0);
    this.wrapped = new Uint8Array(0);
    this.glyphs.length = 0;
    this.links.clear();
    this.dirty.clear();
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
    const index = row * cols + column;
    const data = this.cellData;
    const glyph = data.getUint32(index * 16, true) & 0x00ff_ffff;
    if (glyph !== 0) return this.glyphs[glyph - 1]?.text ?? "";
    const wideTail =
      column > 0 &&
      (data.getUint32((index - 1) * 16, true) & 0x4000_0000) !== 0;
    return wideTail ? "" : " ";
  }
  readCellLine(line: number): readonly string[] {
    const row = line - this.viewportOriginLine();
    if (row < 0 || row >= (this.frame?.rows ?? 0)) return [];
    return Array.from({ length: this.frame?.cols ?? 0 }, (_, col) =>
      this.grapheme(row, col),
    );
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
      cellCount: this.linkIds.length,
      linkIds: this.linkIds,
      rowWrapped: this.wrapped,
      hyperlinkAt: (index: number) =>
        this.links.get(this.linkIds[index]) ?? null,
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
  selectionText(selection: TerminalBufferSelection): string {
    let { anchor, focus } = selection;
    if (
      anchor.line > focus.line ||
      (anchor.line === focus.line && anchor.column > focus.column)
    )
      [anchor, focus] = [focus, anchor];
    const lines: string[] = [];
    const origin = this.viewportOriginLine();
    const start = Math.max(anchor.line, origin);
    const end = Math.min(focus.line, origin + (this.frame?.rows ?? 0) - 1);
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
          : this.cols - 1;
      lines.push(
        this.readCellLine(line)
          .slice(first, last + 1)
          .join("")
          .trimEnd(),
      );
    }
    return lines.join("\n");
  }
  async selectionTextAsync(
    selection: TerminalBufferSelection,
  ): Promise<string> {
    return (
      (await this.read({ kind: "text", ...selection })) ??
      this.selectionText(selection)
    );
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
    return (
      this.metadata?.markers?.find((marker) => marker.id === id)?.line ?? null
    );
  }
  semanticMarkerColumn(id: number): number | null {
    return (
      this.metadata?.markers?.find((marker) => marker.id === id)?.column ?? null
    );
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
