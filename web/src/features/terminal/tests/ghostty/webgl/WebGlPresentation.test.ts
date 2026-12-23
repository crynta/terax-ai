import { afterEach, expect, it, vi } from "vitest";
import { WebGlCellRenderer } from "@/features/terminal/ghostty/webgl/WebGlCellRenderer";
import type { GhosttyTerminalModelApi } from "@/features/terminal/ghostty/GhosttyTerminalModel";
import { WebGlGlyphAtlas } from "../../../ghostty/webgl/WebGlGlyphAtlas";

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function setup() {
  const methods = new Map<string, ReturnType<typeof vi.fn>>();
  const gl = new Proxy(
    {},
    {
      get: (_, key: string) => {
        if (/^[A-Z_0-9]+$/.test(key)) return 1;
        let method = methods.get(key);
        if (!method) {
          method = vi.fn((_, name) => {
            if (key === "getExtension") return null;
            if (key === "getUniformLocation") return name;
            return {};
          });
          methods.set(key, method);
        }
        return method;
      },
    },
  );
  vi.stubGlobal("document", {
    createElement: () =>
      Object.assign(new EventTarget(), {
        width: 1,
        height: 1,
        style: {},
        setAttribute() {},
        remove() {},
        getContext: (kind: string) => (kind === "webgl2" ? gl : {}),
      }),
  });
  const renderer = new WebGlCellRenderer();
  const cursor = { x: 0, y: 0, visible: true, blinking: false, style: "block" };
  let background = 0;
  let cellCount = 80 * 24;
  let glyphCell = -1;
  const model = {
    cols: 80,
    rows: 24,
    cursor: () => cursor,
    viewportOriginLine: () => 0,
    renderCells: () => ({
      length: cellCount,
      width: () => 1,
      flags: () => 0,
      codepoint: (index: number) => (index === glyphCell ? 65 : 0),
      graphemeLength: () => 0,
      backgroundPacked: () => background,
      foregroundPacked: () => 0xffffff,
      underlineColorPacked: () => 0,
      underlineStyle: () => 0,
      overline: () => false,
    }),
  } as unknown as GhosttyTerminalModelApi;
  try {
    renderer.configure(
      {
        metrics: {
          scale: 1,
          deviceCellWidth: 8,
          deviceCellHeight: 16,
          deviceBaseline: 12,
          cellWidth: 8,
          cellHeight: 16,
          baseline: 12,
          font: {
            family: "monospace",
            size: 14,
            weight: "400",
            lineHeight: 1.2,
            letterSpacing: 0,
          },
        },
        theme: {
          background: [0, 0, 0],
          foreground: [255, 255, 255],
          cursor: [255, 255, 255],
          cursorText: [0, 0, 0],
          selection: { color: [50, 50, 50], alpha: 0.5 },
          palette: [],
        },
        scale: 1,
        contrast: { enhancedContrast: 0, alphaCorrection: 0 },
      },
      () => {},
      () => {},
    );
    renderer.resize(80, 24);
    const frame = {
      model,
      damage: { kind: "none" as const },
      cursorVisible: true,
      textBlinkVisible: true,
      selection: null,
      searchMatchAt: () => 0 as const,
    };
    return {
      renderer,
      frame,
      model,
      cursor,
      methods,
      setBackground: (value: number) => {
        background = value;
      },
      setGrid: (count: number, glyph: number) => {
        cellCount = count;
        glyphCell = glyph;
      },
    };
  } catch (error) {
    renderer.dispose();
    throw error;
  }
}

it("keeps unchanged WebGL frames idle, retains cursor buffers, and presents cached data on request", () => {
  const { renderer, frame, cursor, methods, setBackground, setGrid } = setup();
  try {
    expect(renderer.render(frame)).toBe(true);
    const upload = methods.get("bufferData");
    const glyphUpload = methods.get("bufferSubData");
    const draw = methods.get("drawElementsInstanced");
    upload?.mockClear();
    glyphUpload?.mockClear();
    draw?.mockClear();
    for (let index = 0; index < 100; index++)
      expect(renderer.render(frame)).toBe(false);
    expect(upload).not.toHaveBeenCalled();
    expect(draw).not.toHaveBeenCalled();
    cursor.x++;
    expect(renderer.render(frame)).toBe(true);
    expect(upload).toHaveBeenCalledOnce();
    expect(glyphUpload).not.toHaveBeenCalled();
    upload?.mockClear();
    renderer.requestPresentation();
    expect(renderer.render(frame)).toBe(true);
    expect(upload).not.toHaveBeenCalled();
    expect(glyphUpload).not.toHaveBeenCalled();
    cursor.visible = false;
    renderer.render(frame);
    draw?.mockClear();
    for (let index = 0; index < 100; index++)
      expect(
        renderer.render({ ...frame, cursorVisible: index % 2 === 0 }),
      ).toBe(false);
    expect(draw).not.toHaveBeenCalled();
    upload?.mockClear();
    glyphUpload?.mockClear();
    const rowDamage = {
      ...frame,
      damage: { kind: "rows" as const, ranges: [{ start: 3, end: 3 }] },
    };
    expect(renderer.render(rowDamage)).toBe(true);
    expect(upload).not.toHaveBeenCalled();
    expect(glyphUpload).toHaveBeenCalledOnce();
    expect(glyphUpload?.mock.calls[0][2].byteLength).toBe(80 * 15 * 4);
    setBackground(0x112233);
    expect(renderer.render(rowDamage)).toBe(true);
    expect(upload).toHaveBeenCalledOnce();
    expect(upload?.mock.calls[0][1].length).toBe(9);
    renderer.render({ ...frame, damage: { kind: "full" } });
    const rectangleBytes = renderer.diagnostics().uploadedRectangleBytes;
    upload?.mockClear();
    glyphUpload?.mockClear();
    setBackground(0x223344);
    renderer.render(rowDamage);
    expect(upload).not.toHaveBeenCalled();
    expect(renderer.diagnostics().uploadedRectangleBytes - rectangleBytes).toBe(
      36,
    );
    expect(
      glyphUpload?.mock.calls.some(
        (call) => call[1] === 3 * 36 && call[2].byteLength === 36,
      ),
    ).toBe(true);
    setBackground(0);
    upload?.mockClear();
    expect(renderer.render(rowDamage)).toBe(true);
    expect(upload).not.toHaveBeenCalled();
    cursor.visible = true;
    renderer.render(frame);
    renderer.canvas.dispatchEvent(new Event("webglcontextrestored"));
    upload?.mockClear();
    expect(renderer.render(frame)).toBe(true);
    expect(
      upload?.mock.calls.some(
        (call) => call[1] instanceof Float32Array && call[1].length === 9,
      ),
    ).toBe(true);

    // Shrink without replacing the backing store. The bottom row and cursor
    // must still be drawn within the visible 79-by-23 grid.
    cursor.y = 22;
    const cellCount = 79 * 23;
    const glyphCell = 22 * 79 + cursor.x;
    setGrid(cellCount, glyphCell);
    vi.spyOn(WebGlGlyphAtlas.prototype, "glyph").mockReturnValue({
      originOffsetX: 0,
      originOffsetY: 0,
      width: 7,
      height: 13,
      uvMinX: 0,
      uvMinY: 0,
      uvMaxX: 1,
      uvMaxY: 1,
      intrinsicColor: false,
      exact: false,
    });
    glyphUpload?.mockClear();
    renderer.resize(79, 23);
    expect(renderer.render(frame)).toBe(true);
    expect(renderer.canvas.width).toBe(640);
    expect(renderer.canvas.height).toBe(384);
    expect(methods.get("viewport")).toHaveBeenLastCalledWith(0, 16, 632, 368);
    expect(methods.get("uniform2f")).toHaveBeenCalledWith(
      "u_resolution",
      632,
      368,
    );
    expect(methods.get("uniform4f")).toHaveBeenCalledWith(
      "u_cursor_box",
      8,
      336,
      16,
      352,
    );
    const attributes = glyphUpload?.mock.calls.find(
      ([, offset, data]) =>
        offset === 0 &&
        data instanceof Float32Array &&
        data.length === cellCount * 15,
    )?.[2];
    expect(attributes?.[glyphCell * 15 + 2]).toBeCloseTo(7 / 632, 7);
    expect(attributes?.[glyphCell * 15 + 3]).toBeCloseTo(13 / 368, 7);
  } finally {
    renderer.dispose();
  }
});

it("tints only below-text pictures and paints the cursor before the glyphs", async () => {
  const { renderer, frame, model, methods, setBackground, setGrid } = setup();
  setBackground(0x040608);
  setGrid(80 * 24, 8);
  vi.spyOn(WebGlGlyphAtlas.prototype, "glyph").mockReturnValue({
    originOffsetX: -2,
    originOffsetY: 0,
    width: 9,
    height: 13,
    uvMinX: 0,
    uvMinY: 0,
    uvMaxX: 1,
    uvMaxY: 1,
    intrinsicColor: false,
    exact: false,
  });
  const cells = model.renderCells();
  // Columns six and seven form one wide cell on the first selected row.
  Object.assign(model, {
    renderCells: () => ({
      ...cells,
      width: (index: number) => (index === 6 ? 2 : index === 7 ? 0 : 1),
    }),
  });
  const bitmap = { width: 1, height: 1, pixels: Uint8Array.of(0, 0, 0, 255) };
  Object.assign(model, {
    viewportOriginLine: () => 10,
    images: {
      bitmaps: new Map([[1, bitmap]]),
      placements: [0, 1, 2].map((layer) => [
        1,
        layer,
        0,
        0,
        0,
        0,
        20,
        20,
        0,
        0,
        1,
        1,
      ]),
    },
  });
  const selected = {
    ...frame,
    damage: { kind: "full" as const },
    selection: {
      startColumn: 7,
      startLine: 10,
      endColumn: 2,
      endLine: 12,
      left: 2,
      right: 7,
      rectangular: false,
    },
  };
  try {
    expect(renderer.render(selected)).toBe(false);
    await vi.dynamicImportSettled();
    expect(renderer.render(selected)).toBe(true);
    const overlay = () =>
      methods.get("bufferData")?.mock.calls.at(-1)?.[1] as Float32Array;
    const rects = overlay();
    expect(rects).toHaveLength(4 * 9);
    expect(rects[0]).toBeCloseTo(8 / 80);
    expect(rects[2]).toBeCloseTo(72 / 80);
    expect(rects[4]).toBeCloseTo(50 / 255);
    expect(rects[7]).toBeCloseTo(0.5);
    expect(rects[9 + 2]).toBe(1);
    expect(rects[18 + 2]).toBeCloseTo(3 / 80);
    expect(rects[27 + 7]).toBe(1);
    const images = methods.get("drawArrays")?.mock.invocationCallOrder ?? [];
    const text =
      methods.get("drawElementsInstanced")?.mock.invocationCallOrder ?? [];
    expect(images).toHaveLength(3);
    expect(text).toHaveLength(3);
    const [below, middle, above] = images;
    const [background, cursor, glyphs] = text;
    const order = [below, background, middle, cursor, glyphs, above];
    expect(order).toEqual([...order].sort((a, b) => a - b));
    const glyphsData = () =>
      methods
        .get("bufferSubData")
        ?.mock.calls.filter(
          ([, , data]) =>
            data instanceof Float32Array && data.length === 80 * 24 * 15,
        )
        .at(-1)?.[2];
    // The following glyph cannot overhang a selection boundary.
    expect(glyphsData()[8 * 15]).toBe(0);
    const uploads = methods.get("bufferData");
    uploads?.mockClear();
    for (let i = 0; i < 10; i++) {
      expect(
        renderer.render({
          ...selected,
          damage: { kind: "none" },
          cursorVisible: i % 2 !== 0,
        }),
      ).toBe(true);
    }
    expect(uploads).not.toHaveBeenCalled();
    selected.selection.rectangular = true;
    renderer.render(selected);
    expect(overlay()[0]).toBeCloseTo(2 / 80);
    expect(overlay()[2]).toBeCloseTo(6 / 80);
    selected.selection.right = 6;
    renderer.render({ ...selected, cursorVisible: false });
    expect(overlay()).toHaveLength(3 * 9);
    expect(overlay()[2]).toBeCloseTo(6 / 80);
    expect(overlay()[9 + 2]).toBeCloseTo(5 / 80);
    Object.assign(model, { images: undefined });
    renderer.render({ ...frame, damage: { kind: "full" } });
    expect(glyphsData()[8 * 15]).toBe(-2);
    expect(overlay()).toHaveLength(9);
  } finally {
    renderer.dispose();
  }
});
