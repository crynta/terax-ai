import type {
  GhosttyTerminalModelApi,
  TerminalBufferPoint,
  TerminalBufferSelection,
} from "../GhosttyTerminalModel";
import { lineEndColumn, wordRange } from "./selectionRanges";

type SelectionMode = "character" | "word" | "line";
const MOUSE_DRAG_THRESHOLD_PX = 3;

// Link activation needs this even when the pointer event is replayed later.
export const selectionChangedByPointer = new WeakSet<Event>();

export type TerminalSelectionBounds = {
  readonly startLine: number;
  readonly startColumn: number;
  readonly endLine: number;
  readonly endColumn: number;
  readonly left: number;
  readonly right: number;
  readonly rectangular: boolean;
};

export type TerminalSelectionControllerOptions = {
  readonly model: GhosttyTerminalModelApi;
  readonly target: HTMLElement;
  readonly cellSize: () => { readonly width: number; readonly height: number };
  /**
   * CSS pixels the drawn grid is moved up inside the target (a pane shorter than its grid
   * during a resize gesture, see `WebGpuTerminalSurface.gridShiftY`); zero when absent.
   */
  readonly gridShiftY?: () => number;
  readonly shouldIgnoreTarget: (target: EventTarget | null) => boolean;
  readonly onChange: () => void;
};

export class TerminalSelectionController {
  private selection: TerminalBufferSelection | null = null;
  private anchorRange: { readonly start: number; readonly end: number } | null =
    null;
  #dragRight: number | null = null;
  private mode: SelectionMode = "character";
  private pointerId: number | null = null;
  #pendingMouseDrag = false;
  private meaningful = false;
  private lastClientX = 0;
  private lastClientY = 0;
  #autoScrollFrame: number | null = null;
  #pausedDirection = 0;
  private disposed = false;

  constructor(private readonly options: TerminalSelectionControllerOptions) {
    this.selection = options.model.trackedSelection?.() ?? null;
    this.meaningful = this.selection !== null;
    this.#listen("addEventListener");
  }

  #listen(method: "addEventListener" | "removeEventListener"): void {
    const { target } = this.options;
    const listen: HTMLElement["addEventListener"] = target[method].bind(target);
    listen("pointerdown", this.#handlePointerDown);
    listen("mousedown", this.#handleMouseDown);
    listen("pointermove", this.#handlePointerMove);
    listen("pointerup", this.#handlePointerUp);
    listen("pointercancel", this.#handleLostCapture);
    listen("lostpointercapture", this.#handleLostCapture);
  }

  get value(): TerminalBufferSelection | null {
    if (!this.meaningful || !this.selection) return null;
    if (this.#dragRight === null) return this.selection;
    const column = Math.min(this.#dragRight, this.options.model.cols - 1);
    return {
      ...this.selection,
      anchor: { line: this.selection.anchor.line, column },
    };
  }

  text(): string | null {
    const selection = this.value;
    if (!selection) return null;
    const value = this.options.model.selectionText(selection);
    return value === "" ? null : value;
  }

  textAsync(): Promise<string> | null {
    const selection = this.value;
    return selection
      ? (this.options.model.selectionTextAsync?.(selection) ?? null)
      : null;
  }

  normalizedBounds(): TerminalSelectionBounds | null {
    const selection = this.value;
    return selection ? normalizeSelectionBounds(selection) : null;
  }

  reconcile(): boolean {
    const tracked = this.options.model.trackedSelection?.();
    // A native scroll sent before a reversal can move a stationary drag off the edge.
    if (
      this.#pausedDirection &&
      tracked !== null &&
      !this.#atScrollBoundary(this.#pausedDirection)
    ) {
      this.#updateAutoScroll(this.options.target.getBoundingClientRect());
    }
    if (tracked === undefined || selectionsEqual(this.selection, tracked)) {
      return false;
    }
    // Pruning old rows shifts the pin without moving its column. Keep both
    // edges even when that row is outside the native viewport.
    const keepRange =
      this.anchorRange &&
      this.selection &&
      this.anchorRange.end < this.options.model.cols &&
      this.selection.anchor.column === tracked?.anchor.column;
    if (!tracked?.rectangular) this.#dragRight = null;
    this.selection = tracked;
    this.meaningful =
      tracked !== null && (this.meaningful || this.pointerId === null);
    if (tracked && this.pointerId !== null && !keepRange) {
      this.anchorRange = this.#rangeForPoint(tracked.anchor);
    }
    if (!tracked) {
      this.anchorRange = null;
      this.suspend();
    }
    this.options.onChange();
    return true;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.suspend();
    this.#listen("removeEventListener");
  }

  readonly suspend = (): void => {
    const pointerId = this.pointerId;
    if (pointerId === null) return;
    this.pointerId = null;
    this.#stopAutoScroll();
    this.anchorRange = null;
    const { target } = this.options;
    target.ownerDocument.defaultView?.removeEventListener("blur", this.suspend);
    if (target.hasPointerCapture(pointerId))
      target.releasePointerCapture(pointerId);

    if (this.#dragRight !== null) {
      this.reconcile();
      if (this.#dragRight === null) return;
      this.selection = this.value;
      this.commitSelection();
    }

    // Drop a pending click, but never clear a finished or already pruned range.
    if (!this.meaningful && this.selection) {
      this.selection = null;
      if (this.options.model.trackedSelection?.() !== null)
        this.commitSelection();
      this.options.onChange();
    }
  };

  readonly #handleLostCapture = (event: PointerEvent): void => {
    if (event.pointerId === this.pointerId) this.suspend();
  };

  readonly #handlePointerDown = (event: PointerEvent): void => {
    if (
      !shouldStartTerminalSelection(
        event,
        this.options.shouldIgnoreTarget,
        this.options.model.modes().mouseTracking,
      )
    ) {
      return;
    }

    if (this.pointerId !== null && event.pointerId !== this.pointerId) {
      // Suppress a compatibility mousedown that could change the selection mode.
      event.preventDefault();
      return;
    }

    const point = this.pointFromEvent(event);
    if (!point) return;
    // Output may move or prune the pinned anchor before the next render.
    if (event.shiftKey) this.reconcile();
    // Canceling mouse pointerdown would suppress the native click count.
    if (event.pointerType !== "mouse") event.preventDefault();
    event.stopPropagation();
    this.pointerId = event.pointerId;
    this.#pendingMouseDrag = event.pointerType === "mouse";
    const { target } = this.options;
    target.setPointerCapture(event.pointerId);
    // A window can lose focus without hiding the pane or releasing capture.
    target.ownerDocument.defaultView?.addEventListener("blur", this.suspend);
    this.lastClientX = event.clientX;
    this.lastClientY = event.clientY;

    const existingAnchor = event.shiftKey ? this.selection?.anchor : undefined;
    this.mode =
      event.detail >= 3 ? "line" : event.detail === 2 ? "word" : "character";
    this.meaningful = event.shiftKey || this.mode !== "character";
    this.#beginSelection(existingAnchor ?? point, point, event.altKey);
  };

  readonly #handleMouseDown = (event: MouseEvent): void => {
    if (event.button !== 0 || this.pointerId === null || !this.selection)
      return;
    event.preventDefault();
    event.stopPropagation();
    if (event.detail < 2) return;
    const point = this.pointFromEvent(event);
    if (!point) return;

    this.mode = event.detail === 2 ? "word" : "line";
    this.meaningful = true;
    this.#beginSelection(
      this.selection.anchor,
      point,
      this.selection.rectangular,
    );
  };

  #beginSelection(
    anchor: TerminalBufferPoint,
    point: TerminalBufferPoint,
    rectangular: boolean,
  ): void {
    this.anchorRange = this.#rangeForPoint(anchor);
    this.selection = selectionForRanges(
      anchor,
      point,
      this.anchorRange,
      comparePoints(anchor, point) === 0
        ? this.anchorRange
        : this.#rangeForPoint(point),
      rectangular,
    );
    this.commitSelection();
    this.options.onChange();
  }

  readonly #handlePointerMove = (event: PointerEvent): void => {
    if (event.pointerId !== this.pointerId || !this.selection) return;
    // With chorded buttons, releasing the primary button can be a move
    // rather than a pointerup. Also recover if the release was missed.
    if ((event.buttons & 1) === 0) {
      this.suspend();
      return;
    }
    event.preventDefault();
    if (!this.#passedMouseDragThreshold(event)) return;
    this.lastClientX = event.clientX;
    this.lastClientY = event.clientY;
    // Measure once, before notifying the view of a changed selection.
    const rect = this.options.target.getBoundingClientRect();
    this.updateFocus(event, rect);
    if (this.selection && this.pointerId !== null) this.#updateAutoScroll(rect);
  };

  readonly #handlePointerUp = (event: PointerEvent): void => {
    if (event.pointerId !== this.pointerId) return;
    event.preventDefault();
    if (this.#passedMouseDragThreshold(event)) this.updateFocus(event);
    this.suspend();
  };

  #passedMouseDragThreshold(event: PointerEvent): boolean {
    if (this.meaningful || !this.#pendingMouseDrag) return true;
    // The last position remains the press position until the threshold is met.
    const distance = Math.hypot(
      event.clientX - this.lastClientX,
      event.clientY - this.lastClientY,
    );
    this.#pendingMouseDrag = distance < MOUSE_DRAG_THRESHOLD_PX;
    return !this.#pendingMouseDrag;
  }

  private updateFocus(
    event: Pick<PointerEvent, "clientX" | "clientY" | "altKey">,
    rect = this.options.target.getBoundingClientRect(),
  ): void {
    this.reconcile();
    const point = this.pointFromEvent(event, rect);
    if (!point || !this.selection || !this.anchorRange) return;
    const focusRange = this.#rangeForPoint(point);
    const selection = selectionForRanges(
      this.selection.anchor,
      point,
      this.anchorRange,
      focusRange,
      this.selection.rectangular || event.altKey,
    );
    if (selectionsEqual(this.value ?? this.selection, selection)) return;
    if (event instanceof Event) selectionChangedByPointer.add(event);
    this.selection = selection;
    this.meaningful = true;
    this.commitSelection();
    this.options.onChange();
  }

  #rangeForPoint(point: TerminalBufferPoint): {
    readonly start: number;
    readonly end: number;
  } {
    const cells =
      this.mode === "character"
        ? null
        : this.options.model.readCellLine(point.line, true);
    // A native anchor may be pinned in scrollback outside the cached viewport.
    if (!cells?.length) return { start: point.column, end: point.column };
    return this.mode === "word"
      ? wordRange(cells, point.column)
      : { start: 0, end: lineEndColumn(cells) };
  }

  private pointFromEvent(
    { clientX, clientY }: Pick<MouseEvent, "clientX" | "clientY">,
    dragBounds?: DOMRect,
  ): TerminalBufferPoint | null {
    const rect = dragBounds ?? this.options.target.getBoundingClientRect();
    const cell = this.options.cellSize();
    if (cell.width <= 0 || cell.height <= 0) return null;
    if (
      !dragBounds &&
      (clientX < rect.left ||
        clientX >= rect.right ||
        clientY < rect.top ||
        clientY >= rect.bottom)
    ) {
      return null;
    }
    const column = clampInteger(
      Math.floor((clientX - rect.left) / cell.width),
      0,
      this.options.model.cols - 1,
    );
    const row = clampInteger(
      Math.floor(
        (clientY - rect.top + (this.options.gridShiftY?.() ?? 0)) / cell.height,
      ),
      0,
      this.options.model.rows - 1,
    );
    return {
      line: this.options.model.bufferLineAtViewportRow(row),
      column,
    };
  }

  #atScrollBoundary(direction: number): boolean {
    const { offset, history } = this.options.model.scrollPosition();
    return direction < 0 ? offset >= history : offset <= 0;
  }

  #scrollOverflow({ top, bottom }: DOMRect): number {
    return this.lastClientY - Math.max(top, Math.min(this.lastClientY, bottom));
  }

  #updateAutoScroll(rect: DOMRect): void {
    this.#pausedDirection = 0;
    if (!this.#scrollOverflow(rect)) {
      this.#stopAutoScroll();
      return;
    }
    if (this.#autoScrollFrame !== null) return;
    const focusAtPointer = (bounds: DOMRect) => {
      this.updateFocus(
        {
          clientX: this.lastClientX,
          clientY: this.lastClientY,
          altKey: this.selection?.rectangular ?? false,
        },
        bounds,
      );
    };
    let lastFrame: number | null = null;
    let pendingRows = 0;
    const tick = (now: number) => {
      this.#autoScrollFrame = null;
      if (this.pointerId === null) return;
      const currentRect = this.options.target.getBoundingClientRect();
      // Layout can move the pane back under a stationary pointer between frames.
      const overflow = this.#scrollOverflow(currentRect);
      if (!overflow) return;
      const cellHeight = Math.max(1, this.options.cellSize().height);
      const direction = Math.sign(overflow);
      // Native scroll requests are asynchronous. Finish the drag focus on
      // the last visible row once the viewport reports the requested edge.
      if (this.#atScrollBoundary(direction)) {
        this.#pausedDirection = direction;
        focusAtPointer(currentRect);
        return;
      }
      if (pendingRows !== 0 && Math.sign(pendingRows) !== direction)
        pendingRows = 0;
      if (lastFrame === null) {
        pendingRows = direction;
      } else {
        // Scroll in rows per second and drop elapsed time after a stalled frame.
        const elapsed = Math.max(0, Math.min(50, now - lastFrame));
        const speed = Math.min(
          120,
          Math.max(15, (Math.abs(overflow) / cellHeight) * 30),
        );
        pendingRows += (direction * speed * elapsed) / 1000;
      }
      lastFrame = now;
      const rows = Math.trunc(pendingRows);
      pendingRows -= rows;
      if (rows !== 0) {
        if (!this.options.model.scrollBy(rows)) return;
        focusAtPointer(currentRect);
      }
      // Scrolling can invalidate the selection when focus reconciles with the model.
      if (this.selection && this.pointerId !== null)
        this.#autoScrollFrame = requestAnimationFrame(tick);
    };
    this.#autoScrollFrame = requestAnimationFrame(tick);
  }

  #stopAutoScroll(): void {
    this.#pausedDirection = 0;
    if (this.#autoScrollFrame !== null)
      cancelAnimationFrame(this.#autoScrollFrame);
    this.#autoScrollFrame = null;
  }

  private commitSelection(): void {
    // A longer word can extend a rectangle past both ends of the first word.
    // Pin the first word during the drag. The outer corner can wrap to a
    // different row during resize, so only pin that corner on release.
    this.#dragRight = null;
    if (
      this.selection &&
      this.anchorRange &&
      this.selection.anchor.column > this.anchorRange.end
    ) {
      this.#dragRight = this.selection.anchor.column;
      this.selection = {
        ...this.selection,
        anchor: {
          line: this.selection.anchor.line,
          column: this.anchorRange.end,
        },
      };
    }
    this.options.model.setSelection?.(this.selection);
  }
}

export function shouldStartTerminalSelection(
  event: Pick<
    PointerEvent,
    "button" | "defaultPrevented" | "shiftKey" | "target"
  >,
  shouldIgnoreTarget: (target: EventTarget | null) => boolean,
  mouseTracking: boolean,
): boolean {
  return (
    !event.defaultPrevented &&
    event.button === 0 &&
    !shouldIgnoreTarget(event.target) &&
    (!mouseTracking || event.shiftKey)
  );
}

export function selectionBoundsContain(
  bounds: TerminalSelectionBounds,
  line: number,
  column: number,
): boolean {
  if (line < bounds.startLine || line > bounds.endLine) return false;
  if (bounds.rectangular)
    return column >= bounds.left && column <= bounds.right;
  return (
    (line !== bounds.startLine || column >= bounds.startColumn) &&
    (line !== bounds.endLine || column <= bounds.endColumn)
  );
}

export function normalizeSelectionBounds(
  selection: TerminalBufferSelection,
): TerminalSelectionBounds {
  const anchorBeforeFocus =
    comparePoints(selection.anchor, selection.focus) <= 0;
  const start = anchorBeforeFocus ? selection.anchor : selection.focus;
  const end = anchorBeforeFocus ? selection.focus : selection.anchor;
  return {
    startLine: start.line,
    startColumn: start.column,
    endLine: end.line,
    endColumn: end.column,
    left: Math.min(selection.anchor.column, selection.focus.column),
    right: Math.max(selection.anchor.column, selection.focus.column),
    rectangular: selection.rectangular,
  };
}

function selectionForRanges(
  anchor: TerminalBufferPoint,
  focus: TerminalBufferPoint,
  anchorRange: { readonly start: number; readonly end: number },
  focusRange: { readonly start: number; readonly end: number },
  rectangular: boolean,
): TerminalBufferSelection {
  // A rectangle spans the outer edges of both words, even if one
  // contains the other or the drag crosses rows from right to left.
  const forward = rectangular
    ? anchorRange.start <= focusRange.start
    : comparePoints(anchor, focus) <= 0;
  const right = rectangular
    ? Math.max(anchorRange.end, focusRange.end)
    : (forward ? focusRange : anchorRange).end;
  return {
    anchor: {
      line: anchor.line,
      column: forward ? anchorRange.start : right,
    },
    focus: {
      line: focus.line,
      column: forward ? right : focusRange.start,
    },
    rectangular,
  };
}

function comparePoints(
  left: TerminalBufferPoint,
  right: TerminalBufferPoint,
): number {
  return left.line === right.line
    ? left.column - right.column
    : left.line - right.line;
}

function selectionsEqual(
  left: TerminalBufferSelection | null,
  right: TerminalBufferSelection | null,
): boolean {
  if (left === right) return true;
  if (!left || !right) return false;
  return (
    left.rectangular === right.rectangular &&
    comparePoints(left.anchor, right.anchor) === 0 &&
    comparePoints(left.focus, right.focus) === 0
  );
}

function clampInteger(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return min;
  return Math.min(max, Math.max(min, Math.trunc(value)));
}
