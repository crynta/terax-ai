import { readFile } from "node:fs/promises";
import { AdaptedGhosttyTerminalModel } from "@/features/terminal/ghostty/AdaptedGhosttyTerminalModel";
import { TeraxGhostty } from "@terax/ghostty-core/adapted";
import { describe, expect, it, vi } from "vitest";
import { NativeTerminalModel } from "../../../ghostty/core/NativeTerminalModel";
import { TerminalLinkInteraction } from "../../../ghostty/core/TerminalLinkInteraction";
import type {
  GhosttyTerminalModelApi,
  TerminalBufferSelection,
} from "../../../ghostty/GhosttyTerminalModel";
import {
  normalizeSelectionBounds,
  selectionBoundsContain,
  shouldStartTerminalSelection,
  TerminalSelectionController,
} from "../../../ghostty/selection/TerminalSelectionController";
import { ghosttyWasmPath } from "../../ghosttyWasmPath";

describe("selection across renderer replacement", () => {
  it("adopts native selection immediately and reconciles pruning without clearing the model", () => {
    let tracked: TerminalBufferSelection | null = {
      anchor: { line: 4, column: 1 },
      focus: { line: 4, column: 5 },
      rectangular: false,
    };
    const model = {
      trackedSelection: () => tracked,
      selectionText: vi.fn(() => "hello"),
      setSelection: vi.fn(),
    } as unknown as GhosttyTerminalModelApi;
    const target = {
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    } as unknown as HTMLElement;
    const create = () =>
      new TerminalSelectionController({
        model,
        target,
        cellSize: () => ({ width: 8, height: 16 }),
        shouldIgnoreTarget: () => false,
        onChange: vi.fn(),
      });
    const original = create();
    original.dispose();
    const replacement = create();
    expect(replacement.text()).toBe("hello");
    expect(replacement.normalizedBounds()).toMatchObject({
      startLine: 4,
      endLine: 4,
      startColumn: 1,
      endColumn: 5,
    });
    tracked = null;
    expect(replacement.reconcile()).toBe(true);
    expect(replacement.text()).toBeNull();
    tracked = {
      anchor: { line: 0, column: 0 },
      focus: { line: 0, column: 2 },
      rectangular: false,
    };
    expect(replacement.reconcile()).toBe(true);
    expect(replacement.value).toEqual(tracked);
    replacement.dispose();
    expect(model.setSelection).not.toHaveBeenCalled();
  });
});

describe("terminal selection pointer ownership", () => {
  it("updates only selected rows without rebuilding native text or accumulating duplicate uploads", async () => {
    const bytes = await readFile(ghosttyWasmPath("ghostty-vt.wasm"));
    const core = await TeraxGhostty.loadBytes(Uint8Array.from(bytes).buffer);
    const model = new AdaptedGhosttyTerminalModel(core, {
      backend: "ghostty-webgpu",
      cols: 120,
      rows: 40,
    });
    try {
      model.write(new TextEncoder().encode("hello terminal"));
      model.consumeDamage();
      const revision = model.revision();
      const updates = model.diagnostics().renderStateUpdates;
      for (let column = 1; column < 12; column++)
        model.setSelection({
          anchor: { line: 0, column: 0 },
          focus: { line: 0, column },
          rectangular: false,
        });
      expect(model.consumeDamage()).toEqual({
        kind: "rows",
        ranges: [{ start: 0, end: 0 }],
      });
      expect(model.diagnostics().renderStateUpdates).toBe(updates);
      expect(model.revision()).toBe(revision);
      const selection = model.trackedSelection();
      if (!selection) throw new Error("Expected the tracked selection");
      expect(model.selectionText(selection)).toBe("hello termin");
      model.setSelection(null);
      expect(model.consumeDamage()).toEqual({
        kind: "rows",
        ranges: [{ start: 0, end: 0 }],
      });
      model.write(new TextEncoder().encode(" next"));
      expect(model.consumeDamage().kind).not.toBe("none");
      expect(model.renderCells().codepoint(0)).toBe(104);
    } finally {
      model.dispose();
    }
  });

  it("drags in both directions across real Ghostty render synchronization", async () => {
    const bytes = await readFile(ghosttyWasmPath("ghostty-vt.wasm"));
    const core = await TeraxGhostty.loadBytes(Uint8Array.from(bytes).buffer);
    const model = new AdaptedGhosttyTerminalModel(core, {
      backend: "ghostty-webgpu",
      cols: 80,
      rows: 24,
    });
    const fixture = dragFixture(model);
    try {
      model.write(new TextEncoder().encode("hello terminal"));
      fixture.pointer("pointerdown", 5);
      fixture.controller.reconcile();
      model.write(new TextEncoder().encode(" output"));
      fixture.controller.reconcile();
      fixture.pointer("pointermove", 45);
      fixture.controller.reconcile();
      fixture.pointer("pointerup", 45);
      expect(fixture.controller.text()).toBe("hello");
      fixture.pointer("pointerdown", 45);
      fixture.controller.reconcile();
      fixture.pointer("pointermove", 5);
      fixture.controller.reconcile();
      fixture.pointer("pointerup", 5);
      expect(fixture.controller.text()).toBe("hello");
      fixture.pointer("pointerdown", 5);
      fixture.controller.reconcile();
      fixture.pointer("pointerup", 45);
      expect(fixture.controller.text()).toBe("hello");
    } finally {
      fixture.controller.dispose();
      model.dispose();
    }
  });

  it("selects the text drawn under the pointer while the grid is shifted up, across real Ghostty rows", async () => {
    const bytes = await readFile(ghosttyWasmPath("ghostty-vt.wasm"));
    const core = await TeraxGhostty.loadBytes(Uint8Array.from(bytes).buffer);
    const model = new AdaptedGhosttyTerminalModel(core, {
      backend: "ghostty-webgpu",
      cols: 80,
      rows: 24,
    });
    // One row (20 px) of the grid is moved off the top of a shorter pane.
    const fixture = dragFixture(model, () => 20);
    try {
      model.write(new TextEncoder().encode("alpha\r\nbravo\r\ncharlie"));
      fixture.pointer("pointerdown", 5, 10);
      fixture.controller.reconcile();
      fixture.pointer("pointermove", 45, 10);
      fixture.controller.reconcile();
      fixture.pointer("pointerup", 45, 10);
      expect(fixture.controller.text()).toBe("bravo");
    } finally {
      fixture.controller.dispose();
      model.dispose();
    }
  });

  it("retains a single-click drag anchor through render frames without selecting a click", () => {
    const fixture = dragFixture();
    fixture.pointer("pointerdown", 15);
    fixture.controller.reconcile();
    expect(fixture.controller.value).toBeNull();
    expect(fixture.tracked()?.anchor.column).toBe(1);
    fixture.pointer("pointermove", 16);
    expect(fixture.controller.value).toBeNull();
    fixture.pointer("pointermove", 45);
    fixture.controller.reconcile();
    fixture.pointer("pointerup", 45);
    expect(fixture.controller.value).toEqual({
      anchor: { line: 0, column: 1 },
      focus: { line: 0, column: 4 },
      rectangular: false,
    });
    const changes = fixture.onChange.mock.calls.length;
    fixture.pointer("pointermove", 75);
    expect(fixture.onChange).toHaveBeenCalledTimes(changes);
    fixture.pointer("pointerdown", 25);
    fixture.controller.reconcile();
    fixture.pointer("pointerup", 25);
    expect(fixture.tracked()).toBeNull();
    fixture.controller.dispose();
  });

  it("keeps an in-progress selection attached to its original pointer", () => {
    const fixture = dragFixture();
    try {
      fixture.pointer("pointerdown", 15);
      fixture.pointer("pointermove", 45);
      expect(fixture.pointer("pointerdown", 65, 10, false, 2)).toBe(false);
      fixture.pointer("pointermove", 75, 10, false, 2);
      fixture.pointer("pointerup", 75, 10, false, 2);
      expect(fixture.target.hasPointerCapture(1)).toBe(true);
      expect(fixture.controller.value?.focus.column).toBe(4);

      fixture.pointer("pointerup", 55);
      expect(fixture.controller.value).toEqual({
        anchor: { line: 0, column: 1 },
        focus: { line: 0, column: 5 },
        rectangular: false,
      });
      expect(fixture.hasCapture()).toBe(false);
    } finally {
      fixture.controller.dispose();
    }
  });

  it.each([false, true])(
    "treats a one-pixel move across a cell edge as a click (pointermove: %s)",
    (moved) => {
      const fixture = dragFixture();
      try {
        fixture.pointer("pointerdown", 19);
        if (moved) {
          fixture.pointer("pointermove", 20);
          expect(fixture.controller.value).toBeNull();
        }
        fixture.pointer("pointerup", 20);
        expect(fixture.controller.value).toBeNull();
        expect(fixture.tracked()).toBeNull();
      } finally {
        fixture.controller.dispose();
      }
    },
  );

  it("disarms a modified link press when a three-pixel drag selects across a cell edge", () => {
    const fixture = dragFixture();
    const onActivate = vi.fn();
    const links = new TerminalLinkInteraction({
      target: fixture.target as unknown as HTMLElement,
      keyTarget: new EventTarget() as unknown as Window,
      isModifier: (event) => event.ctrlKey,
      cellAt: (x) => ({ row: 0, column: Math.floor(x / 10) }),
      blocked: () => false,
      hitAt: () => ({
        kind: "url",
        uri: "https://example.com",
        text: "https://example.com",
        segments: [{ row: 0, start: 1, end: 3 }],
      }),
      overlay: { show: vi.fn(), hide: vi.fn() },
      setPointerCursor: vi.fn(),
      onActivate,
    });
    try {
      fixture.pointer("pointerdown", 19, 10, true);
      fixture.pointer("pointermove", 22, 10, true);
      expect(fixture.controller.value?.focus.column).toBe(2);
      fixture.pointer("pointerup", 22, 10, true);
      expect(onActivate).not.toHaveBeenCalled();
    } finally {
      links.dispose();
      fixture.controller.dispose();
    }
  });

  it("keeps an active drag precise when it returns near its starting point", () => {
    const fixture = dragFixture();
    try {
      fixture.pointer("pointerdown", 19);
      fixture.pointer("pointermove", 45);
      fixture.pointer("pointerup", 20);
      expect(fixture.controller.value?.focus.column).toBe(2);
    } finally {
      fixture.controller.dispose();
    }
  });

  it.each(["ghostty-vt", "ghostty-vt-scalar"])(
    "keeps paths, combined accents and wide cells together on double-click (%s)",
    async (artifact) => {
      const bytes = await readFile(ghosttyWasmPath(`${artifact}.wasm`));
      const core = await TeraxGhostty.loadBytes(Uint8Array.from(bytes).buffer);
      const model = new AdaptedGhosttyTerminalModel(core, {
        backend: "ghostty-webgpu",
        cols: 80,
        rows: 24,
      });
      const fixture = dragFixture(model);
      const select = (column: number) => {
        const x = column * 10 + 5;
        fixture.pointer("pointerdown", x);
        fixture.mouseDown(2, x);
        fixture.pointer("pointerup", x);
        return fixture.controller.text();
      };
      try {
        model.write(
          new TextEncoder().encode(
            '日本語 de\u0301ja (src/my-file.ts:12:3),"a_b"|cmd',
          ),
        );
        for (let col = 0; col < 6; col++) expect(select(col)).toBe("日本語");
        expect(select(8)).toBe("de\u0301ja");
        expect(select(12)).toBe("(");
        expect(select(13)).toBe("src/my-file.ts:12:3");
        expect(select(28)).toBe("src/my-file.ts:12:3");
        expect(select(32)).toBe(")");
        expect(select(33)).toBe(",");
        expect(select(36)).toBe("a_b");
        expect(select(39)).toBe("|");
        expect(select(40)).toBe("cmd");
      } finally {
        fixture.controller.dispose();
        model.dispose();
      }
    },
  );

  it.each(["ghostty-vt", "ghostty-vt-scalar"])(
    "copies entire words in a rectangle dragged across rows in either direction (%s)",
    async (artifact) => {
      const bytes = await readFile(ghosttyWasmPath(`${artifact}.wasm`));
      const core = await TeraxGhostty.loadBytes(Uint8Array.from(bytes).buffer);
      const model = new AdaptedGhosttyTerminalModel(core, {
        backend: "ghostty-webgpu",
        cols: 80,
        rows: 24,
      });
      const { altDoubleClick, controller, pointer } = dragFixture(model);
      try {
        model.write(
          new TextEncoder().encode(
            "alpha bravo\r\ncharl delta\r\nprojectname\r\n  log info",
          ),
        );
        const both = "alpha bravo\ncharl delta";
        const nested = "projectname\n  log info";
        for (const [clientX, clientY, endX, endY, text] of [
          [85, 10, 25, 30, both],
          [25, 30, 85, 10, both],
          [25, 10, 85, 30, both],
          [85, 30, 25, 10, both],
          [35, 50, 35, 70, nested],
          [35, 70, 35, 50, nested],
        ] as const) {
          altDoubleClick(clientX, clientY);
          pointer("pointerup", endX, endY);
          expect(controller.text()).toBe(text);
        }
      } finally {
        controller.dispose();
        model.dispose();
      }
    },
  );

  it.each(["ghostty-vt", "ghostty-vt-scalar"])(
    "distinguishes wide spaces, glyph tails and wrap padding on clicks (%s)",
    async (artifact) => {
      const bytes = await readFile(ghosttyWasmPath(`${artifact}.wasm`));
      const core = await TeraxGhostty.loadBytes(Uint8Array.from(bytes).buffer);
      const model = new AdaptedGhosttyTerminalModel(core, {
        backend: "ghostty-webgpu",
        cols: 8,
        rows: 4,
      });
      const { pointer, mouseDown, controller } = dragFixture(model);
      const click = (column: number, detail = 2) => {
        const x = column * 10 + 5;
        pointer("pointerdown", x);
        mouseDown(detail, x);
        pointer("pointerup", x);
        return controller.text();
      };
      const write = (text: string) =>
        model.write(new TextEncoder().encode(`\x1b[H\x1b[2J${text}`));
      try {
        write("abc\u3000def");
        expect(click(3)).toBe("\u3000");
        expect(click(4)).toBe("\u3000");
        expect(click(5)).toBe("def");

        write("abcdefg界");
        expect(click(6)).toBe("abcdefg");
        expect(click(6, 3)).toBe("abcdefg");
        expect(controller.value?.focus.column).toBe(6);

        write("abcdef界");
        expect(click(7)).toBe("abcdef界");
        expect(click(6, 3)).toBe("abcdef界");
        expect(controller.value?.focus.column).toBe(7);
      } finally {
        controller.dispose();
        model.dispose();
      }
    },
  );

  it.each([
    [2, 2, 6],
    [3, 0, 12],
  ])(
    "keeps both edges of an offscreen anchor when a %i-click drag reverses",
    (clicks, start, end) => {
      const { controller, model, pointer, mouseDown } = dragFixture();
      let origin = 4;
      vi.spyOn(model, "bufferLineAtViewportRow").mockImplementation(
        (row) => origin + row,
      );
      vi.spyOn(model, "readCellLine").mockImplementation((line) =>
        line < origin ? [] : Array.from("  alpha delta   "),
      );
      try {
        pointer("pointerdown", 35);
        mouseDown(clicks, 35);
        pointer("pointermove", 95, 30);

        // Output prunes an older row. The original line survives in history
        // while the native viewport no longer contains its cells.
        origin = 5;
        model.setSelection?.({
          anchor: { line: 3, column: start },
          focus: { line: 4, column: 12 },
          rectangular: false,
        });
        expect(controller.reconcile()).toBe(true);
        origin = 2;
        pointer("pointermove", 35);
        expect(controller.value?.anchor).toEqual({ line: 3, column: end });

        origin = 5;
        model.setSelection?.({
          anchor: { line: 2, column: end },
          focus: { line: 1, column: start },
          rectangular: false,
        });
        expect(controller.reconcile()).toBe(true);
        pointer("pointerup", 35);
        expect(controller.value?.anchor).toEqual({ line: 2, column: start });
      } finally {
        controller.dispose();
      }
    },
  );

  it("keeps a pinned word's column after it leaves the cached viewport", () => {
    const fixture = dragFixture();
    try {
      fixture.pointer("pointerdown", 35);
      fixture.mouseDown(2, 35);
      fixture.model.setSelection?.({
        anchor: { line: 0, column: 7 },
        focus: { line: 0, column: 11 },
        rectangular: false,
      });
      vi.spyOn(fixture.model, "readCellLine").mockImplementation((line) =>
        line === 0 ? [] : Array.from("new row"),
      );
      fixture.pointer("pointermove", 45, 30);
      expect(fixture.controller.value).toEqual({
        anchor: { line: 0, column: 7 },
        focus: { line: 1, column: 6 },
        rectangular: false,
      });
    } finally {
      fixture.controller.dispose();
    }
  });

  it.each(["ghostty-vt", "ghostty-vt-scalar"])(
    "keeps the original word when the far corner of an Alt drag wraps (%s)",
    async (artifact) => {
      const bytes = await readFile(ghosttyWasmPath(`${artifact}.wasm`));
      const core = await TeraxGhostty.loadBytes(Uint8Array.from(bytes).buffer);
      const model = new AdaptedGhosttyTerminalModel(core, {
        backend: "ghostty-webgpu",
        cols: 36,
        rows: 9,
      });
      const { altDoubleClick, controller, pointer } = dragFixture(model);
      try {
        model.write(
          new TextEncoder().encode(
            "     cat abcdefghijklmnop\r\nabcdefghijklmnopqrstuv\r\n     dog xyz",
          ),
        );
        altDoubleClick(65, 10);
        pointer("pointermove", 25, 30);
        expect(controller.text()).toBe(
          "     cat abcdefghijklm\nabcdefghijklmnopqrstuv",
        );

        // The right edge wraps onto a new row. The original word doesn't.
        model.resize(12, 9);
        controller.reconcile();
        pointer("pointerup", 65, 110);
        expect(controller.text()).toBe("cat\nijk\n\nfgh\nrst\ndog");
        expect(model.trackedSelection()).toEqual(controller.value);
      } finally {
        controller.dispose();
        model.dispose();
      }
    },
  );

  it.each(["unchanged", "pruned", "replaced"])(
    "keeps the current selection on blur after an Alt drag (%s)",
    (end) => {
      const { controller, model, pointer, altDoubleClick } = dragFixture();
      vi.spyOn(model, "readCellLine").mockImplementation((line) =>
        Array.from(line === 0 ? "   cat " : "longword"),
      );
      try {
        altDoubleClick(45, 10);
        pointer("pointermove", 15, 30);
        const rectangle = controller.value;
        expect(rectangle?.anchor.column).toBe(7);
        const replacement = {
          anchor: { line: 2, column: 0 },
          focus: { line: 2, column: 1 },
          rectangular: false,
        };
        if (end === "pruned") model.setSelection?.(null);
        if (end === "replaced") model.setSelection?.(replacement);
        const commit = vi.spyOn(model, "setSelection");
        window.dispatchEvent(new Event("blur"));
        expect(commit).toHaveBeenCalledTimes(end === "unchanged" ? 1 : 0);
        const expected =
          end === "unchanged"
            ? rectangle
            : end === "pruned"
              ? null
              : replacement;
        expect(controller.value).toEqual(expected);
        expect(model.trackedSelection?.()).toEqual(expected);
      } finally {
        controller.dispose();
      }
    },
  );

  it.each([80, 12])(
    "keeps the original word when older rows are pruned mid-drag at %i columns",
    (cols) => {
      const { controller, model, altDoubleClick, pointer } = dragFixture();
      const lines = [
        "history",
        "     cat xyz",
        "abcdefghijklmn",
        "     dog end",
      ];
      vi.spyOn(model, "readCellLine").mockImplementation((line) =>
        Array.from(lines[line]?.padEnd(model.cols).slice(0, model.cols) ?? ""),
      );
      try {
        altDoubleClick(65, 30);
        pointer("pointermove", 15, 50);
        expect(controller.normalizedBounds()).toMatchObject({
          left: 0,
          right: 13,
        });

        // Prune one line above the two pins, just as Ghostty does.
        const pinned = model.trackedSelection?.();
        if (!pinned) throw new Error("Missing drag selection");
        lines.shift();
        Object.assign(model, { cols });
        model.setSelection?.({
          anchor: { line: 0, column: Math.min(cols - 1, pinned.anchor.column) },
          focus: { line: 1, column: pinned.focus.column },
          rectangular: true,
        });
        pointer("pointerup", 65, 50);
        expect(controller.normalizedBounds()).toMatchObject({
          startLine: 0,
          endLine: 2,
          left: 5,
          right: 7,
        });
      } finally {
        controller.dispose();
      }
    },
  );

  it("extends the current anchor after reflow and drops a pruned anchor before Shift-click", () => {
    const fixture = dragFixture();
    try {
      fixture.pointer("pointerdown", 15);
      fixture.pointer("pointerup", 45);
      fixture.model.setSelection?.({
        anchor: { line: 1, column: 7 },
        focus: { line: 1, column: 10 },
        rectangular: false,
      });
      const extend = () => {
        fixture.pointer("pointerdown", 35, 10, false, 1, true);
        fixture.pointer("pointerup", 35);
        return fixture.controller.value?.anchor;
      };
      expect(extend()).toEqual({ line: 1, column: 7 });
      fixture.model.setSelection?.(null);
      expect(extend()).toEqual({ line: 0, column: 3 });
    } finally {
      fixture.controller.dispose();
    }
  });

  it("selects words and lines using the native mouse click count", () => {
    const fixture = dragFixture();
    try {
      const read = vi.spyOn(fixture.model, "readCellLine");
      expect(fixture.pointer("pointerdown", 35)).toBe(true);
      expect(read).not.toHaveBeenCalled();
      expect(fixture.mouseDown(2, 35)).toBe(false);
      expect(read).toHaveBeenCalledOnce();
      fixture.pointer("pointerup", 35);
      expect(fixture.controller.value?.anchor.column).toBe(2);
      expect(fixture.controller.value?.focus.column).toBe(6);

      fixture.pointer("pointerdown", 35);
      fixture.mouseDown(3, 35);
      fixture.pointer("pointerup", 35);
      expect(fixture.controller.value?.anchor.column).toBe(0);
      expect(fixture.controller.value?.focus.column).toBe(12);
    } finally {
      fixture.controller.dispose();
    }
  });

  it.each([0, 2])(
    "stops extending a drag when the primary button is no longer down (buttons: %s)",
    (buttons) => {
      const fixture = dragFixture();
      try {
        fixture.pointer("pointerdown", 15);
        fixture.pointer("pointermove", 45);
        expect(fixture.controller.value?.focus.column).toBe(4);

        fixture.setButtons(buttons);
        expect(fixture.pointer("pointermove", 75)).toBe(true);
        expect(fixture.hasCapture()).toBe(false);
        fixture.setButtons(1);
        fixture.pointer("pointermove", 85);
        expect(fixture.controller.value?.focus.column).toBe(4);
      } finally {
        fixture.controller.dispose();
      }
    },
  );

  it("keeps the pending anchor pinned across reflow and discards it on lost capture", () => {
    const fixture = dragFixture();
    fixture.pointer("pointerdown", 15);
    fixture.model.setSelection?.({
      anchor: { line: 1, column: 2 },
      focus: { line: 1, column: 2 },
      rectangular: false,
    });
    fixture.controller.reconcile();
    expect(fixture.controller.value).toBeNull();
    fixture.pointer("pointermove", 45);
    expect(fixture.controller.value?.anchor).toEqual({ line: 1, column: 2 });
    fixture.pointer("pointerup", 45);
    fixture.pointer("pointerdown", 15);
    fixture.pointer("lostpointercapture", 15);
    expect(fixture.tracked()).toBeNull();
    fixture.pointer("pointermove", 45);
    expect(fixture.controller.value).toBeNull();
    fixture.controller.dispose();
  });

  it("stops autoscrolling when the history boundary is reached", () => {
    let frame: FrameRequestCallback | undefined;
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
      frame = callback;
      return 1;
    });
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const fixture = dragFixture();
    try {
      fixture.pointer("pointerdown", 15);
      fixture.pointer("pointermove", 45, -20);
      const tick = frame;
      frame = undefined;
      tick?.(16);
      expect(fixture.model.scrollBy).toHaveBeenCalledOnce();
      expect(frame).toBeUndefined();
    } finally {
      fixture.controller.dispose();
      vi.unstubAllGlobals();
    }
  });

  it.each([
    { dragged: false, release: 15 },
    { dragged: false, release: 55 },
    { dragged: true, release: 55 },
  ])(
    "does not clear a selection pruned at pointerup (dragged $dragged, x=$release)",
    ({ dragged, release }) => {
      const fixture = dragFixture();
      try {
        fixture.pointer("pointerdown", 15);
        if (dragged) fixture.pointer("pointermove", 45);
        fixture.model.setSelection?.(null);
        const commit = vi.spyOn(fixture.model, "setSelection");
        fixture.onChange.mockClear();

        fixture.pointer("pointerup", release);

        expect(fixture.hasCapture()).toBe(false);
        expect(fixture.controller.value).toBeNull();
        expect(fixture.onChange).toHaveBeenCalledOnce();
        expect(commit).not.toHaveBeenCalled();
      } finally {
        fixture.controller.dispose();
      }
    },
  );

  it("does not start autoscroll if the anchor was pruned before a move", () => {
    const requestFrame = vi.fn();
    vi.stubGlobal("requestAnimationFrame", requestFrame);
    const fixture = dragFixture();
    try {
      fixture.pointer("pointerdown", 15);
      fixture.model.setSelection?.(null);
      fixture.pointer("pointermove", 45, -20);
      expect(fixture.hasCapture()).toBe(false);
      expect(requestFrame).not.toHaveBeenCalled();

      fixture.pointer("pointerdown", 25, 10, false, 2);
      fixture.pointer("pointerup", 55, 10, false, 2);
      expect(fixture.controller.value?.focus.column).toBe(5);
    } finally {
      fixture.controller.dispose();
      vi.unstubAllGlobals();
    }
  });

  it("does not schedule another scroll when scrollback prunes the selection", () => {
    let frame: FrameRequestCallback | undefined;
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
      frame = callback;
      return 1;
    });
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const fixture = dragFixture();
    const scrollBy = vi.mocked(fixture.model.scrollBy);
    scrollBy.mockImplementation(() => {
      fixture.model.setSelection?.(null);
      return true;
    });
    try {
      fixture.pointer("pointerdown", 15);
      fixture.pointer("pointermove", 45, -20);
      expect(fixture.controller.value).not.toBeNull();
      const tick = frame;
      frame = undefined;
      tick?.(16);

      expect(scrollBy).toHaveBeenCalledOnce();
      expect(fixture.controller.value).toBeNull();
      expect(fixture.hasCapture()).toBe(false);
      expect(frame).toBeUndefined();
    } finally {
      fixture.controller.dispose();
      vi.unstubAllGlobals();
    }
  });

  it("stops a drag on window blur without changing the selected range", () => {
    let frame: FrameRequestCallback | undefined;
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
      frame = callback;
      return 1;
    });
    const cancel = vi.fn();
    vi.stubGlobal("cancelAnimationFrame", cancel);
    const fixture = dragFixture();
    try {
      fixture.pointer("pointerdown", 15);
      fixture.pointer("pointermove", 45, -20);
      const selected = fixture.tracked();
      expect(selected).not.toBeNull();
      expect(frame).toBeDefined();
      window.dispatchEvent(new Event("blur"));
      expect(fixture.hasCapture()).toBe(false);
      expect(cancel).toHaveBeenCalledWith(1);

      // A late frame or release outside the pane must not change the selection.
      frame?.(16);
      fixture.pointer("pointerup", 220, 100);
      expect(fixture.model.scrollBy).not.toHaveBeenCalled();
      expect(fixture.controller.value).toEqual(selected);
      expect(fixture.tracked()).toEqual(selected);
    } finally {
      fixture.controller.dispose();
      vi.unstubAllGlobals();
    }
  });

  it("releases a pending click on window blur and accepts a new pointer", () => {
    const fixture = dragFixture();
    try {
      fixture.pointer("pointerdown", 15);
      window.dispatchEvent(new Event("blur"));
      expect(fixture.hasCapture()).toBe(false);
      expect(fixture.tracked()).toBeNull();
      fixture.pointer("pointerdown", 35, 10, false, 2);
      fixture.pointer("pointerup", 55, 10, false, 2);
      expect(fixture.controller.value?.focus.column).toBe(5);
    } finally {
      fixture.controller.dispose();
    }
  });

  it("measures the pane once per drag move and again on each scroll frame", () => {
    let frame: FrameRequestCallback | undefined;
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
      frame = callback;
      return 1;
    });
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const fixture = dragFixture();
    const measure = vi.spyOn(fixture.target, "getBoundingClientRect");
    vi.mocked(fixture.model.scrollBy).mockReturnValue(true);
    try {
      fixture.pointer("pointerdown", 15);
      measure.mockClear();
      fixture.pointer("pointermove", 45);
      expect(measure).toHaveBeenCalledOnce();
      expect(frame).toBeUndefined();

      fixture.pointer("pointermove", 45, 490);
      expect(measure).toHaveBeenCalledTimes(2);
      frame?.(0);
      expect(measure).toHaveBeenCalledTimes(3);
      expect(fixture.model.scrollBy).toHaveBeenCalledExactlyOnceWith(1);

      fixture.setBottom(520);
      frame?.(16);
      expect(measure).toHaveBeenCalledTimes(4);
      expect(fixture.model.scrollBy).toHaveBeenCalledOnce();
    } finally {
      fixture.controller.dispose();
      vi.unstubAllGlobals();
    }
  });

  it("stops autoscrolling when the pane grows under a stationary pointer", () => {
    let frame: FrameRequestCallback | undefined;
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
      frame = callback;
      return 1;
    });
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const fixture = dragFixture();
    try {
      fixture.setBottom(400);
      fixture.pointer("pointerdown", 15);
      fixture.pointer("pointermove", 45, 450);
      const tick = frame;
      expect(tick).toBeDefined();

      fixture.setBottom(480);
      frame = undefined;
      tick?.(16);

      expect(fixture.model.scrollBy).not.toHaveBeenCalled();
      expect(frame).toBeUndefined();
    } finally {
      fixture.controller.dispose();
      vi.unstubAllGlobals();
    }
  });

  it.each([
    { y: -20, edge: 10, step: -1, line: 0, blur: true },
    { y: 500, edge: 0, step: 1, line: 33, blur: false },
  ])(
    "stops a native drag when a later frame reaches offset $edge",
    ({ y, edge, step, line, blur }) => {
      const raf = vi.fn<(callback: FrameRequestCallback) => number>();
      raf.mockImplementation(() => raf.mock.calls.length);
      vi.stubGlobal("requestAnimationFrame", raf);
      vi.stubGlobal("cancelAnimationFrame", vi.fn());
      const send = vi.fn(() => true);
      const model = new NativeTerminalModel(
        { backend: "ghostty-webgpu", cols: 80, rows: 24 },
        send,
        vi.fn(),
        vi.fn(),
        vi.fn(),
      );
      let offset = edge + step;
      vi.spyOn(model, "scrollPosition").mockImplementation(() => ({
        offset,
        history: 10,
      }));
      vi.spyOn(model, "viewportOriginLine").mockImplementation(
        () => 10 - offset,
      );
      const fixture = dragFixture(model);
      try {
        fixture.pointer("pointerdown", 15);
        fixture.pointer("pointermove", 45, y);
        raf.mock.calls[0][0](16);
        expect(send).toHaveBeenCalledWith({ kind: "scrollBy", lines: step });
        send.mockClear();
        offset = edge;
        raf.mock.calls[1][0](66);
        expect(send).not.toHaveBeenCalledWith(
          expect.objectContaining({ kind: "scrollBy" }),
        );
        expect(raf).toHaveBeenCalledTimes(2);
        expect(fixture.controller.value?.focus.line).toBe(line);

        fixture.pointer("pointermove", 45, 480 - y);
        raf.mock.calls[2][0](82);
        expect(send).toHaveBeenCalledWith({ kind: "scrollBy", lines: -step });
        // Reverse the drag before the previous scroll reaches the viewport.
        fixture.pointer("pointermove", 45, y);
        raf.mock.calls[3][0](98);
        fixture.controller.reconcile();
        expect(raf).toHaveBeenCalledTimes(4);
        offset = edge + step;
        fixture.controller.reconcile();
        fixture.controller.reconcile();
        expect(raf).toHaveBeenCalledTimes(5);
        send.mockClear();
        raf.mock.calls[4][0](114);
        expect(send).toHaveBeenCalledWith({ kind: "scrollBy", lines: step });
        offset = edge;
        raf.mock.calls[5][0](130);
        if (blur) window.dispatchEvent(new Event("blur"));
        else fixture.pointer("pointerup", 45, y);
        expect(fixture.hasCapture()).toBe(false);
        offset = edge + step;
        fixture.controller.reconcile();
        expect(raf).toHaveBeenCalledTimes(6);

        // Wheel and keyboard reversals still reach the host before its next frame.
        offset = edge;
        model.scrollBy(step);
        expect(send).toHaveBeenLastCalledWith({
          kind: "scrollBy",
          lines: step,
        });
      } finally {
        fixture.controller.dispose();
        model.dispose();
        vi.unstubAllGlobals();
      }
    },
  );

  it("moves the same number of rows on 60 Hz and 144 Hz displays", () => {
    let frame: FrameRequestCallback | undefined;
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
      frame = callback;
      return 1;
    });
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const scrollForOneSecond = (refreshRate: number) => {
      const fixture = dragFixture();
      const scrollBy = vi.mocked(fixture.model.scrollBy);
      scrollBy.mockReturnValue(true);
      try {
        fixture.pointer("pointerdown", 15);
        fixture.pointer("pointermove", 45, 540);
        for (let i = 0; i <= refreshRate; i++) {
          const tick = frame;
          frame = undefined;
          tick?.((i * 1000) / refreshRate);
        }
        return scrollBy.mock.calls.reduce((total, [rows]) => total + rows, 0);
      } finally {
        fixture.controller.dispose();
      }
    };
    try {
      const at60Hz = scrollForOneSecond(60);
      const at144Hz = scrollForOneSecond(144);
      expect(at60Hz).toBeGreaterThan(0);
      expect(at144Hz).toBeGreaterThan(0);
      expect(Math.abs(at60Hz - at144Hz)).toBeLessThanOrEqual(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("selects the cell that is drawn under the pointer while the grid is shifted up", () => {
    // A pane shorter than its grid during a resize gesture shows the grid moved up by 40 px.
    let shift = 40;
    const fixture = dragFixture(undefined, () => shift);
    fixture.pointer("pointerdown", 15, 10);
    fixture.pointer("pointermove", 45, 50);
    fixture.pointer("pointerup", 45, 50);
    // 10 + 40 is in row 2, 50 + 40 in row 4 (rows are 20 px).
    expect(fixture.controller.value).toEqual({
      anchor: { line: 2, column: 1 },
      focus: { line: 4, column: 4 },
      rectangular: false,
    });
    fixture.pointer("pointerdown", 15, 10);
    fixture.pointer("pointerup", 15, 10);
    shift = 0;
    fixture.pointer("pointerdown", 15, 10);
    fixture.pointer("pointermove", 45, 50);
    fixture.pointer("pointerup", 45, 50);
    expect(fixture.controller.value?.anchor.line).toBe(0);
    expect(fixture.controller.value?.focus.line).toBe(2);
    fixture.controller.dispose();
  });

  it("does not capture a pointer already claimed by a resize separator", () => {
    expect(
      shouldStartTerminalSelection(
        {
          button: 0,
          defaultPrevented: true,
          shiftKey: false,
          target: null,
        },
        () => false,
        false,
      ),
    ).toBe(false);
  });

  it("keeps Shift selection available when an application tracks the mouse", () => {
    expect(
      shouldStartTerminalSelection(
        {
          button: 0,
          defaultPrevented: false,
          shiftKey: true,
          target: null,
        },
        () => false,
        true,
      ),
    ).toBe(true);
  });
});

function dragFixture(
  realModel?: GhosttyTerminalModelApi,
  gridShiftY?: () => number,
) {
  let tracked: TerminalBufferSelection | null = null;
  let capture: number | null = null;
  let bottom = 480;
  const target = Object.assign(new EventTarget(), {
    ownerDocument: document,
    setPointerCapture: (id: number) => {
      capture = id;
    },
    hasPointerCapture: (id: number) => capture === id,
    releasePointerCapture: () => {
      capture = null;
    },
    getBoundingClientRect: () => ({ left: 0, top: 0, right: 800, bottom }),
  });
  const model =
    realModel ??
    ({
      cols: 80,
      rows: 24,
      modes: () => ({ mouseTracking: false }),
      trackedSelection: () => tracked,
      setSelection: (value: TerminalBufferSelection | null) => {
        tracked = value;
      },
      bufferLineAtViewportRow: (row: number) => row,
      readCellLine: () => Array.from("  alpha delta   "),
      scrollPosition: () => ({ offset: 1, history: 2 }),
      scrollBy: vi.fn(() => false),
    } as unknown as GhosttyTerminalModelApi);
  const onChange = vi.fn();
  let buttons = 1;
  const controller = new TerminalSelectionController({
    model,
    target: target as unknown as HTMLElement,
    cellSize: () => ({ width: 10, height: 20 }),
    gridShiftY,
    shouldIgnoreTarget: () => false,
    onChange,
  });
  return {
    controller,
    model,
    onChange,
    target,
    tracked: () => tracked,
    setBottom: (value: number) => {
      bottom = value;
    },
    pointer: (
      type: string,
      clientX: number,
      clientY = 10,
      ctrlKey = false,
      pointerId = 1,
      shiftKey = false,
    ) =>
      target.dispatchEvent(
        Object.assign(new Event(type, { cancelable: true }), {
          pointerId,
          button: 0,
          buttons: type === "pointerup" ? 0 : buttons,
          pointerType: "mouse",
          detail: 0,
          ctrlKey,
          shiftKey,
          altKey: false,
          clientX,
          clientY,
        }),
      ),
    altDoubleClick: (clientX: number, clientY: number) => {
      const start = { clientX, clientY, altKey: true };
      target.dispatchEvent(
        new PointerEvent("pointerdown", {
          ...start,
          pointerId: 1,
          pointerType: "mouse",
        }),
      );
      target.dispatchEvent(
        new MouseEvent("mousedown", { ...start, detail: 2 }),
      );
    },
    mouseDown: (detail: number, clientX: number) =>
      target.dispatchEvent(
        Object.assign(new Event("mousedown", { cancelable: true }), {
          button: 0,
          detail,
          clientX,
          clientY: 10,
        }),
      ),
    hasCapture: () => capture !== null,
    setButtons: (value: number) => {
      buttons = value;
    },
  };
}

describe("terminal selection geometry", () => {
  it("normalizes backward selections", () => {
    expect(
      normalizeSelectionBounds({
        anchor: { line: 8, column: 2 },
        focus: { line: 3, column: 7 },
        rectangular: false,
      }),
    ).toEqual({
      startLine: 3,
      startColumn: 7,
      endLine: 8,
      endColumn: 2,
      left: 2,
      right: 7,
      rectangular: false,
    });
  });

  it("matches linear selections across row boundaries", () => {
    const selection: TerminalBufferSelection = {
      anchor: { line: 3, column: 7 },
      focus: { line: 5, column: 2 },
      rectangular: false,
    };
    const bounds = normalizeSelectionBounds(selection);
    expect(selectionBoundsContain(bounds, 3, 6)).toBe(false);
    expect(selectionBoundsContain(bounds, 3, 7)).toBe(true);
    expect(selectionBoundsContain(bounds, 4, 0)).toBe(true);
    expect(selectionBoundsContain(bounds, 5, 2)).toBe(true);
    expect(selectionBoundsContain(bounds, 5, 3)).toBe(false);
  });

  it("matches rectangular selections in either drag direction", () => {
    const selection: TerminalBufferSelection = {
      anchor: { line: 5, column: 8 },
      focus: { line: 2, column: 3 },
      rectangular: true,
    };
    const bounds = normalizeSelectionBounds(selection);
    expect(selectionBoundsContain(bounds, 2, 3)).toBe(true);
    expect(selectionBoundsContain(bounds, 4, 6)).toBe(true);
    expect(selectionBoundsContain(bounds, 5, 9)).toBe(false);
    expect(selectionBoundsContain(bounds, 1, 6)).toBe(false);
  });
});
