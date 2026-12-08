import { readFile } from "node:fs/promises";
import { TeraxGhostty } from "@terax/ghostty-core/adapted";
import { beforeAll, describe, expect, it } from "vitest";
import { AdaptedGhosttyTerminalModel } from "@/modules/terminal/ghostty/AdaptedGhosttyTerminalModel";
import {
  PLAIN_STYLE,
  STYLE_BOLD,
  type StyledScreen,
} from "@/modules/terminal/ghostty/core/styledViewport";

const FG = 0xcccccc;
const BG = 0x101820;
const RED = 0xff0000;
const GREEN = 0x00ff00;
const PALETTE = Array.from({ length: 16 }, (_, index) =>
  index === 1 ? RED : index === 2 ? GREEN : 0x808080,
);

/** The style of `text.split("\n")[line]` at `column`. */
function styleAt(screen: StyledScreen, line: number, column: number) {
  const runs = screen.lines[line - screen.from];
  let at = 0;
  for (let i = 0; i < runs.length; i += 2) {
    if (column < at + runs[i]) {
      return runs[i + 1] === PLAIN_STYLE ? null : screen.styles[runs[i + 1]];
    }
    at += runs[i];
  }
  return null;
}

describe.each([
  ["ghostty-vt", "soa"],
  ["ghostty-vt", "gpu"],
  ["ghostty-vt-scalar", "gpu"],
] as const)("readStyledScreen (%s, %s cells)", (artifact, format) => {
  let core: TeraxGhostty;
  beforeAll(async () => {
    const bytes = await readFile(
      new URL(
        `../../../../packages/ghostty-core/adapted/${artifact}.wasm`,
        import.meta.url,
      ),
    );
    core = await TeraxGhostty.loadBytes(Uint8Array.from(bytes).buffer);
  });

  function create(cols = 20, rows = 6) {
    const model = new AdaptedGhosttyTerminalModel(core, {
      backend: "ghostty-webgpu",
      cols,
      rows,
    });
    model.setColors(FG, BG, FG, PALETTE);
    const write = (text: string) => {
      model.write(new TextEncoder().encode(text));
      // A GPU surface consumes frames; reading must not switch it back.
      if (format === "gpu") model.consumeGpuFrame();
    };
    return { model, write };
  }

  it("matches the plain text and carries colours and bold", () => {
    const { model, write } = create();
    try {
      write("\x1b[31mred\x1b[0m plain\r\n\x1b[1;32mbold green\x1b[0m");
      const screen = model.readStyledScreen(100, BG);
      expect(screen).not.toBeNull();
      if (!screen) return;
      expect(screen.text).toBe(model.readText(100));
      expect(styleAt(screen, 0, 0)).toMatchObject({ fg: RED, flags: 0 });
      expect(styleAt(screen, 0, 5)).toMatchObject({ fg: FG, bg: BG });
      expect(styleAt(screen, 1, 0)?.fg).toBe(GREEN);
      expect((styleAt(screen, 1, 0)?.flags ?? 0) & STYLE_BOLD).toBe(STYLE_BOLD);
      expect(model.renderFormat()).toBe(format);
    } finally {
      model.dispose();
    }
  });

  it("joins wrapped rows and skips wide spacers like the plain text", () => {
    const { model, write } = create(10, 6);
    try {
      write("abcdefghijklmnop\r\na世b \x1b[44mbar\x1b[0m");
      const screen = model.readStyledScreen(100, BG);
      if (!screen) throw new Error("no screen");
      expect(screen.text).toBe(model.readText(100));
      expect(screen.text.split("\n")[0]).toBe("abcdefghijklmnop");
      const second = screen.text.split("\n")[1];
      expect(styleAt(screen, 1, second.indexOf("bar"))?.bg).not.toBe(BG);
      const runs = screen.lines[1 - screen.from];
      const length = runs.reduce(
        (sum, value, index) => (index % 2 === 0 ? sum + value : sum),
        0,
      );
      expect(length).toBe(second.length);
    } finally {
      model.dispose();
    }
  });

  it("puts scrollback above the visible rows, unstyled", () => {
    const { model, write } = create(20, 4);
    try {
      write(
        Array.from({ length: 12 }, (_, i) => `\x1b[31mline ${i}\x1b[0m`).join(
          "\r\n",
        ),
      );
      const screen = model.readStyledScreen(8, BG);
      if (!screen) throw new Error("no screen");
      expect(screen.text).toBe(model.readText(8));
      const lines = screen.text.split("\n");
      expect(lines[lines.length - 1]).toBe("line 11");
      expect(screen.from).toBe(lines.length - screen.lines.length);
      expect(screen.from).toBeGreaterThan(0);
      expect(styleAt(screen, lines.length - 1, 0)?.fg).toBe(RED);
    } finally {
      model.dispose();
    }
  });

  it("is null while the view is scrolled up, and works after presentation was released", () => {
    const { model, write } = create(20, 4);
    try {
      write(Array.from({ length: 12 }, (_, i) => `row ${i}`).join("\r\n"));
      model.releasePresentationResources();
      const screen = model.readStyledScreen(50, BG);
      expect(screen?.text).toBe(model.readText(50));
      expect(model.renderFormat()).toBe(format);
      model.scrollBy(-3);
      expect(model.readStyledScreen(50, BG)).toBeNull();
    } finally {
      model.dispose();
    }
  });
});
