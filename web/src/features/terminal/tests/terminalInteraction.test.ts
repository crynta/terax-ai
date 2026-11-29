import { TerminalLinkInteraction } from "@shared/modules/terminal/ghostty/core/TerminalLinkInteraction";
import type { TerminalLinkHit } from "@shared/modules/terminal/ghostty/core/terminalLinks";
import type { GhosttyTerminalModelApi } from "@shared/modules/terminal/ghostty/GhosttyTerminalModel";
import { GhosttyInputController } from "@shared/modules/terminal/ghostty/input/GhosttyInputController";
import { describe, expect, it, vi } from "vitest";

const reads = vi.hoisted(() => [] as ((text: string) => void)[]);
vi.mock("@shared/modules/terminal/lib/terminalClipboard", () => ({
  readTerminalClipboard: () =>
    new Promise<string>((resolve) => {
      reads.push(resolve);
    }),
}));

function makeInput(nativeInput?: GhosttyTerminalModelApi["nativeInput"]) {
  const input = document.createElement("textarea");
  const target = document.createElement("div");
  const model = {
    nativeInput,
    cols: 80,
    rows: 24,
    modes: () => ({
      alternateScreen: false,
      bracketedPaste: true,
      focusReporting: false,
      mouseTracking: true,
      synchronizedOutput: false,
    }),
    mode: (mode: number) => mode === 1003 || mode === 1006,
    scrollToBottom: () => false,
    scrollPosition: () => ({ offset: 0, history: 0 }),
    cursor: () => ({ x: 0, y: 0, visible: true }),
    encodeKey: () => new Uint8Array(),
    kittyKeyboardFlags: () => 0,
  } as unknown as GhosttyTerminalModelApi;
  const output: string[] = [];
  const copy = vi.fn(() => true);
  const controller = new GhosttyInputController({
    model,
    input,
    pointerTarget: target,
    cellSize: () => ({ width: 10, height: 20 }),
    gridShiftY: () => 40,
    onData: (bytes) => output.push(new TextDecoder().decode(bytes)),
    onCopy: copy,
    isMac: false,
    isWindows: false,
  });
  return { input, target, output, copy, controller };
}

function key(input: HTMLTextAreaElement, value: string) {
  const event = new KeyboardEvent("keydown", {
    key: value,
    code: `Key${value.toUpperCase()}`,
    ctrlKey: true,
    shiftKey: true,
    cancelable: true,
  });
  input.dispatchEvent(event);
  return event;
}

describe("terminal input boundary", () => {
  it("reports focus to the native model and emits composition bytes once", async () => {
    const nativeInput = vi.fn(() => true);
    const { input, output, controller } = makeInput(nativeInput);
    try {
      await vi.dynamicImportSettled();
      input.dispatchEvent(new FocusEvent("focus"));
      input.dispatchEvent(new CompositionEvent("compositionstart"));
      input.dispatchEvent(
        new InputEvent("beforeinput", { inputType: "insertText", data: "東" }),
      );
      input.dispatchEvent(
        new CompositionEvent("compositionend", { data: "東" }),
      );
      input.dispatchEvent(
        new InputEvent("beforeinput", { inputType: "insertText", data: "東" }),
      );
      expect(nativeInput.mock.calls).toEqual([
        [{ kind: "focus", focused: true }],
      ]);
      expect(output).toEqual(["東"]);
    } finally {
      controller.dispose();
    }
  });

  it("keeps clipboard order and bracketed paste when the adapted model is active", async () => {
    const { input, output, controller } = makeInput();
    try {
      key(input, "v");
      key(input, "v");
      expect(reads).toHaveLength(2);
      reads[1]("second");
      await Promise.resolve();
      expect(output).toEqual([]);
      reads[0]("first");
      await vi.waitFor(() =>
        expect(output).toEqual([
          "\x1b[200~first\x1b[201~",
          "\x1b[200~second\x1b[201~",
        ]),
      );
    } finally {
      reads.length = 0;
      controller.dispose();
    }
  });

  it("routes copy separately and reports the visible mouse cell during a resize", async () => {
    const { input, target, output, copy, controller } = makeInput();
    try {
      await vi.dynamicImportSettled();
      expect(key(input, "c").defaultPrevented).toBe(true);
      expect(copy).toHaveBeenCalledOnce();
      expect(output).toEqual([]);
      target.dispatchEvent(
        new MouseEvent("mousemove", { clientX: 15, clientY: 25 }),
      );
      expect(output).toEqual(["\x1b[<35;2;4M"]);
    } finally {
      controller.dispose();
    }
  });

  it("opens a modified click on a link but ignores a drag that returns to its start", () => {
    const target = document.createElement("div");
    const link: TerminalLinkHit = {
      kind: "url",
      uri: "https://example.com",
      text: "https://example.com",
      segments: [{ row: 0, start: 0, end: 20 }],
    };
    const onActivate = vi.fn();
    const interaction = new TerminalLinkInteraction({
      target,
      keyTarget: window,
      isModifier: (event) => event.ctrlKey,
      cellAt: (x) => ({ row: 0, column: Math.floor(x / 10) }),
      blocked: () => false,
      hitAt: () => link,
      overlay: { show: () => {}, hide: () => {} },
      setPointerCursor: () => {},
      onActivate,
    });
    const fire = (type: string, clientX: number) =>
      target.dispatchEvent(
        new PointerEvent(type, {
          clientX,
          ctrlKey: true,
          pointerId: 1,
          pointerType: "mouse",
          button: 0,
          buttons: type === "pointerup" ? 0 : 1,
          cancelable: true,
        }),
      );
    try {
      fire("pointerdown", 25);
      fire("pointermove", 80);
      fire("pointerup", 25);
      expect(onActivate).not.toHaveBeenCalled();
      fire("pointerdown", 25);
      fire("pointerup", 25);
      expect(onActivate).toHaveBeenCalledExactlyOnceWith(link);
    } finally {
      interaction.dispose();
    }
  });
});
