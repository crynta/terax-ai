import type { GhosttyTerminalModelApi } from "@/features/terminal/ghostty/GhosttyTerminalModel";
import { KeyAction, type KeyEvent, Mods } from "@terax/ghostty-core/protocol";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FakeElement, FakeTextArea } from "../../../ghostty/input/fakeTextArea";
import { GhosttyInputController } from "../../../ghostty/input/GhosttyInputController";

const clipboard = vi.hoisted(() => ({
  snapshot: vi.fn(
    (text?: string | null): string | Promise<string | null> => text ?? "",
  ),
  resolve: (_text: string | null) => {},
  reject: (_error: Error) => {},
}));

vi.mock("@/features/terminal/lib/terminalClipboard", () => ({
  terminalPasteSnapshot: clipboard.snapshot,
  readTerminalClipboard: () =>
    new Promise<string | null>((resolve, reject) => {
      clipboard.resolve = resolve;
      clipboard.reject = reject;
    }),
}));

const PRESS = "\x1b[118;5u";
const RELEASE = "\x1b[118;5:3u";

function harness(
  flags: number,
  target = new FakeElement(),
  onPaste?: () => boolean,
  bracketedPaste = false,
) {
  const input = new FakeTextArea();
  const onData = vi.fn<(bytes: Uint8Array) => void>();
  const model = {
    cols: 80,
    rows: 24,
    modes: () => ({
      alternateScreen: false,
      bracketedPaste,
      focusReporting: false,
      mouseTracking: false,
      synchronizedOutput: false,
    }),
    mode: () => false,
    scrollToBottom: () => false,
    scrollPosition: () => ({ offset: 0, history: 0 }),
    scrollBy: () => false,
    cursor: () => ({
      x: 0,
      y: 0,
      visible: true,
      blinking: false,
      style: "block",
    }),
    encodeKey: (event: KeyEvent) => {
      const encoder = new TextEncoder();
      if (event.utf8 === "c")
        return encoder.encode(flags === 0 ? "\x03" : "\x1b[99;5u");
      if (flags === 0) return encoder.encode("\x16");
      if (event.action !== KeyAction.RELEASE) return encoder.encode(PRESS);
      return encoder.encode(
        (event.mods & Mods.CTRL) !== 0 ? RELEASE : "\x1b[118;1:3u",
      );
    },
    kittyKeyboardFlags: () => flags,
  } as unknown as GhosttyTerminalModelApi;
  const controller = new GhosttyInputController({
    model,
    input: input as unknown as HTMLTextAreaElement,
    pointerTarget: target as unknown as HTMLElement,
    getSelection: () => "selected text",
    onPaste,
    cellSize: () => ({ width: 10, height: 20 }),
    onData,
    onCopy: () => true,
    isMac: false,
    isWindows: true,
  });
  const key = (
    type: "keydown" | "keyup",
    repeat = false,
    ctrlKey = true,
    letter = "v",
    code = `Key${letter.toUpperCase()}`,
  ) =>
    input.dispatchEvent(
      Object.assign(new Event(type, { bubbles: true, cancelable: true }), {
        key: letter,
        code,
        keyCode: letter.toUpperCase().charCodeAt(0),
        ctrlKey,
        shiftKey: false,
        altKey: false,
        metaKey: false,
        repeat,
        isComposing: false,
        getModifierState: () => false,
      }),
    );
  const pressPaste = () => {
    key("keydown");
    key("keyup");
    return { resolve: clipboard.resolve, reject: clipboard.reject };
  };
  const sent = () =>
    onData.mock.calls.map(([bytes]) => new TextDecoder().decode(bytes));
  return { controller, model, input, key, pressPaste, sent, onData };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("Ctrl+V forwarded as a key when the clipboard has no text", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it.each([
    [0, "\x03", "KeyC"],
    [3, "\x1b[99;5u", "KeyC"],
    [3, "\x1b[99;5u", "KeyX"],
  ])(
    "discards pending pastes when Ctrl+C is forwarded (flags: %s, sequence: %s, code: %s)",
    async (flags, interrupt, code) => {
      const { controller, key, pressPaste, sent } = harness(flags);
      try {
        const first = pressPaste();
        const second = pressPaste();
        second.resolve("second");
        await settle();
        expect(sent()).toEqual([]);

        key("keydown", false, true, "c", code);
        const next = pressPaste();
        next.resolve("next");
        await settle();
        expect(sent()).toEqual([interrupt, "next"]);

        first.resolve("first");
        await settle();
        expect(sent()).toEqual([interrupt, "next"]);
      } finally {
        controller.dispose();
      }
    },
  );

  it.each([true, false])(
    "cancels the paste only when the native terminal accepts Ctrl+C (accepted: %s)",
    async (accepted) => {
      const { controller, model, key, pressPaste } = harness(3);
      const nativeInput = vi.fn(() => accepted);
      model.nativeInput = nativeInput;
      try {
        const read = pressPaste();
        key("keydown", false, true, "c", "KeyX");
        expect(nativeInput).toHaveBeenCalledExactlyOnceWith(
          expect.objectContaining({ kind: "key", utf8: "c" }),
        );
        key("keyup", false, true, "c", "KeyX");
        read.resolve("before");
        await settle();
        expect(nativeInput).toHaveBeenCalledTimes(2);
        expect(nativeInput).toHaveBeenLastCalledWith(
          accepted
            ? expect.objectContaining({
                kind: "key",
                action: KeyAction.RELEASE,
              })
            : { kind: "paste", text: "before" },
        );
      } finally {
        controller.dispose();
      }
    },
  );

  it.each([
    [0, "\u0441", true],
    [3, "\u0441", false],
    [0, "x", false],
    [3, "x", false],
  ] as const)(
    "matches native Ctrl on the physical C key to the layout (flags %s, %s)",
    async (flags, letter, cancels) => {
      const { controller, model, key, pressPaste } = harness(flags);
      const nativeInput = vi.fn(() => true);
      model.nativeInput = nativeInput;
      try {
        const read = pressPaste();
        key("keydown", false, true, letter, "KeyC");
        read.resolve("paste");
        await settle();
        expect(nativeInput).toHaveBeenCalledTimes(cancels ? 1 : 2);
        if (!cancels)
          expect(nativeInput).toHaveBeenLastCalledWith({
            kind: "paste",
            text: "paste",
          });
      } finally {
        controller.dispose();
      }
    },
  );

  it("keeps a pending paste when Ctrl+Shift+C copies a selection", async () => {
    const { controller, input, pressPaste, sent } = harness(3);
    try {
      const read = pressPaste();
      const copy = new KeyboardEvent("keydown", {
        key: "C",
        code: "KeyC",
        ctrlKey: true,
        shiftKey: true,
        cancelable: true,
      });
      input.dispatchEvent(copy);
      expect(copy.defaultPrevented).toBe(true);
      read.resolve("before");
      await settle();
      expect(sent()).toEqual(["before"]);
    } finally {
      controller.dispose();
    }
  });

  it("suppresses Windows Ctrl+V when the preceding copy fails", async () => {
    const { controller, key, sent } = harness(3);
    try {
      key("keydown");
      key("keyup");
      clipboard.resolve(null);
      await settle();
      expect(sent()).toEqual([]);
    } finally {
      controller.dispose();
    }
  });

  it.each([false, true])(
    "uses V's release modifiers even when the clipboard resolves late (%s)",
    async (late) => {
      const { controller, key, sent } = harness(3);
      try {
        key("keydown");
        if (late) key("keyup", false, false);
        clipboard.resolve("");
        await settle();
        if (!late) key("keyup", false, false);
        expect(sent()).toEqual([PRESS, "\x1b[118;1:3u"]);
      } finally {
        controller.dispose();
      }
    },
  );

  it.each([
    [3, true, true],
    [3, true, false],
    [3, false, true],
    [3, false, false],
    [0, true, true],
    [0, true, false],
  ] as const)(
    "pairs native Ctrl+V releases only with accepted presses (flags %i, accepted %s, late %s)",
    async (flags, accepted, late) => {
      const { controller, model, key } = harness(flags);
      const nativeInput = vi.fn(() => accepted);
      model.nativeInput = nativeInput;
      try {
        key("keydown");
        if (late) key("keyup", false, false);
        clipboard.resolve("");
        await settle();
        if (!late) key("keyup", false, false);
        expect(nativeInput).toHaveBeenNthCalledWith(
          1,
          expect.objectContaining({ action: KeyAction.PRESS, mods: Mods.CTRL }),
        );
        if (accepted) {
          expect(nativeInput).toHaveBeenCalledTimes(2);
          expect(nativeInput).toHaveBeenLastCalledWith(
            expect.objectContaining({ action: KeyAction.RELEASE, mods: 0 }),
          );
        } else expect(nativeInput).toHaveBeenCalledOnce();
      } finally {
        controller.dispose();
      }
    },
  );

  it.each([
    [false, false],
    [false, true],
    [true, false],
    [true, true],
  ] as const)(
    "releases a forwarded V when composition starts before keyup (native %s, late read %s)",
    async (native, late) => {
      const { controller, input, key, model, sent } = harness(3);
      const nativeInput = vi.fn(() => true);
      if (native) model.nativeInput = nativeInput;
      try {
        key("keydown");
        if (!late) {
          clipboard.resolve("");
          await settle();
        }
        input.dispatchEvent(new Event("compositionstart"));
        // The application needs its release, but the IME still owns the DOM event.
        expect(key("keyup", false, false)).toBe(true);
        if (late) {
          clipboard.resolve("");
          await settle();
        }
        key("keyup");
        if (native) {
          expect(nativeInput.mock.calls).toEqual([
            [
              expect.objectContaining({
                action: KeyAction.PRESS,
                mods: Mods.CTRL,
              }),
            ],
            [expect.objectContaining({ action: KeyAction.RELEASE, mods: 0 })],
          ]);
        } else expect(sent()).toEqual([PRESS, "\x1b[118;1:3u"]);
      } finally {
        controller.dispose();
      }
    },
  );

  it.each(["keyup before", "keyup after", "blur after"])(
    "lets the native encoder pair V when the protocol changes during the read (%s)",
    async (release) => {
      const { controller, input, key, model } = harness(0);
      const nativeInput = vi.fn(() => true);
      model.nativeInput = nativeInput;
      let flags = 0;
      model.kittyKeyboardFlags = () => flags;
      try {
        key("keydown");
        if (release === "keyup before") key("keyup", false, false);
        flags = 3;
        clipboard.resolve("");
        await settle();
        if (release === "blur after") {
          // A stale frame can still report legacy mode after the native press.
          flags = 0;
          input.dispatchEvent(new Event("blur"));
        }
        key("keyup", false, false);
        expect(nativeInput).toHaveBeenNthCalledWith(
          1,
          expect.objectContaining({ action: KeyAction.PRESS }),
        );
        expect(nativeInput).toHaveBeenNthCalledWith(
          2,
          expect.objectContaining({ action: KeyAction.RELEASE }),
        );
        expect(nativeInput).toHaveBeenCalledTimes(
          release === "blur after" ? 3 : 2,
        );
      } finally {
        controller.dispose();
      }
    },
  );

  it("does not replace a pending press when the held paste key repeats", async () => {
    const { controller, key, sent } = harness(3);
    try {
      key("keydown");
      const firstRead = clipboard.resolve;
      key("keydown", true);
      const repeatRead = clipboard.resolve;
      key("keyup");
      firstRead("");
      await settle();
      expect(sent()).toEqual([PRESS, RELEASE]);
      expect(repeatRead).toBe(firstRead);
    } finally {
      controller.dispose();
    }
  });

  it("still accepts a separate paste press while an earlier read is pending", async () => {
    const { controller, key, sent } = harness(3);
    try {
      key("keydown");
      const firstRead = clipboard.resolve;
      key("keyup");
      key("keydown");
      const secondRead = clipboard.resolve;
      key("keyup");
      expect(secondRead).not.toBe(firstRead);
      firstRead("");
      secondRead("");
      await settle();
      expect(sent()).toEqual([PRESS, RELEASE, PRESS, RELEASE]);
    } finally {
      controller.dispose();
    }
  });

  it("sends the release with the press when the key is up before the read ends", async () => {
    const { controller, key, sent } = harness(3);
    key("keydown");
    key("keyup");
    expect(sent()).toEqual([]);
    clipboard.resolve("");
    await settle();
    expect(sent()).toEqual([PRESS, RELEASE]);
    controller.dispose();
  });

  it("delivers separate pastes in key order when clipboard reads finish out of order", async () => {
    const { controller, key, sent } = harness(0);
    try {
      key("keydown");
      const firstRead = clipboard.resolve;
      key("keyup");
      key("keydown");
      const secondRead = clipboard.resolve;
      key("keyup");

      secondRead("second");
      await settle();
      expect(sent()).toEqual([]);

      firstRead("first");
      await settle();
      expect(sent()).toEqual(["first", "second"]);
    } finally {
      controller.dispose();
    }
  });

  it("delivers a rejected read as empty in key order", async () => {
    const { controller, pressPaste, sent } = harness(3);
    try {
      const firstRead = pressPaste();
      pressPaste().reject(new Error("clipboard read failed"));
      pressPaste().resolve("third");
      await settle();
      expect(sent()).toEqual([]);

      firstRead.resolve("first");
      await settle();
      expect(sent()).toEqual(["first", PRESS, RELEASE, "third"]);
    } finally {
      controller.dispose();
    }
  });

  it("skips a stalled read and delivers later pastes in key order", async () => {
    vi.useFakeTimers();
    const { controller, pressPaste, sent } = harness(3);
    try {
      const stalledRead = pressPaste();
      const secondRead = pressPaste();
      pressPaste().resolve("third");
      secondRead.resolve("second");
      await vi.advanceTimersByTimeAsync(0);
      expect(sent()).toEqual([]);

      await vi.advanceTimersToNextTimerAsync();
      expect(sent()).toEqual(["second", "third"]);

      stalledRead.resolve("late");
      await vi.advanceTimersByTimeAsync(0);
      expect(sent()).toEqual(["second", "third"]);
    } finally {
      controller.dispose();
    }
  });

  it("clears pending reads and queued results on disposal", async () => {
    vi.useFakeTimers();
    const { controller, pressPaste, sent } = harness(3);
    try {
      const pendingRead = pressPaste();
      pressPaste().resolve("queued");
      await vi.advanceTimersByTimeAsync(0);
      expect(sent()).toEqual([]);

      controller.dispose();
      expect(vi.getTimerCount()).toBe(0);
      pendingRead.resolve("");
      await vi.advanceTimersByTimeAsync(0);
      expect(sent()).toEqual([]);
    } finally {
      controller.dispose();
    }
  });

  it("delivers the next paste when an earlier delivery throws", async () => {
    const { controller, key, onData, sent } = harness(0);
    const error = new Error("terminal write failed");
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    onData.mockImplementationOnce(() => {
      throw error;
    });
    try {
      key("keydown");
      const firstRead = clipboard.resolve;
      key("keyup");
      key("keydown");
      key("keyup");
      clipboard.resolve("second");
      firstRead("first");
      await settle();

      expect(sent()).toEqual(["first", "second"]);
      expect(log).toHaveBeenCalledExactlyOnceWith(
        "[terax] terminal paste failed:",
        error,
      );
    } finally {
      controller.dispose();
    }
  });

  it("releases on the key up when it comes after the read", async () => {
    const { controller, key, sent } = harness(3);
    key("keydown");
    clipboard.resolve("");
    await settle();
    expect(sent()).toEqual([PRESS]);
    key("keyup");
    expect(sent()).toEqual([PRESS, RELEASE]);
    controller.dispose();
  });

  it("releases when the window loses focus before the read ends", async () => {
    const { controller, input, key, sent } = harness(3);
    key("keydown");
    input.dispatchEvent(new Event("blur"));
    clipboard.resolve("");
    await settle();
    expect(sent()).toEqual([PRESS, RELEASE]);
    controller.dispose();
  });

  it("sends nothing but the text when the clipboard has some", async () => {
    const { controller, key, sent } = harness(3);
    key("keydown");
    key("keyup");
    clipboard.resolve("pasted");
    await settle();
    expect(sent()).toEqual(["pasted"]);
    controller.dispose();
  });

  it.each(["paste", "beforeinput"])(
    "keeps native %s behind a keyboard paste already waiting for data",
    async (type) => {
      const { controller, input, pressPaste, sent } = harness(0);
      try {
        const first = pressPaste();
        const nativePaste = Object.assign(
          new Event(type, { cancelable: true }),
          {
            clipboardData: { getData: () => "second" },
            inputType: "insertFromPaste",
            data: "second",
          },
        );
        input.dispatchEvent(nativePaste);
        expect(nativePaste.defaultPrevented).toBe(true);
        expect(sent()).toEqual([]);

        first.resolve("first");
        await settle();
        expect(sent()).toEqual(["first", "second"]);
      } finally {
        controller.dispose();
      }
    },
  );

  it.each(["paste", "beforeinput"])(
    "discards a stale %s snapshot while a terminal copy is pending",
    async (type) => {
      const { controller, input, sent } = harness(0);
      const paste = (snapshot: string) => {
        clipboard.snapshot.mockReturnValueOnce(
          new Promise<string | null>((resolve) => {
            clipboard.resolve = resolve;
          }),
        );
        const event = Object.assign(new Event(type, { cancelable: true }), {
          clipboardData: { getData: () => snapshot },
          inputType: "insertFromPaste",
          data: snapshot || null,
        });
        input.dispatchEvent(event);
        expect(event.defaultPrevented).toBe(true);
      };
      try {
        paste("old");
        expect(sent()).toEqual([]);
        clipboard.resolve("copied");
        await settle();
        expect(sent()).toEqual(["copied"]);

        paste("old");
        clipboard.resolve(null);
        await settle();
        expect(sent()).toEqual(["copied"]);

        paste("");
        clipboard.resolve("new text");
        await settle();
        expect(sent()).toEqual(["copied", "new text"]);
      } finally {
        controller.dispose();
      }
    },
  );

  it.each(["paste", "beforeinput"])(
    "skips %s already handled in capture, including its clipboard read",
    (type) => {
      const { controller, input, sent } = harness(0);
      const getData = vi.fn(() => "duplicate");
      try {
        const event = Object.assign(new Event(type, { cancelable: true }), {
          clipboardData: { getData },
          inputType: "insertFromPaste",
          data: "duplicate",
        });
        event.preventDefault();
        clipboard.snapshot.mockClear();
        input.dispatchEvent(event);
        expect(sent()).toEqual([]);
        expect(getData).not.toHaveBeenCalled();
        expect(clipboard.snapshot).not.toHaveBeenCalled();
      } finally {
        controller.dispose();
      }
    },
  );

  it("uses the beforeinput transfer when the browser omits paste data", () => {
    const { controller, input, sent } = harness(0);
    try {
      const getData = vi.fn(() => "transfer");
      const paste = (data: string | null) => {
        const event = Object.assign(
          new Event("beforeinput", { cancelable: true }),
          {
            inputType: "insertFromPaste",
            dataTransfer: { getData },
            data,
          },
        );
        input.dispatchEvent(event);
        expect(event.defaultPrevented).toBe(true);
      };
      paste(null);
      paste("direct");
      expect(sent()).toEqual(["transfer", "direct"]);
      expect(getData).toHaveBeenCalledExactlyOnceWith("text/plain");
    } finally {
      controller.dispose();
    }
  });

  it("leaves non-text clipboard events alone without a pending terminal copy", () => {
    const { controller, input, sent } = harness(0);
    try {
      const event = Object.assign(new Event("paste", { cancelable: true }), {
        clipboardData: { getData: () => "", types: [] },
      });
      input.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(false);
      expect(sent()).toEqual([]);
    } finally {
      controller.dispose();
    }
  });

  it("tells the program about a picture with an empty paste", () => {
    const { controller, input, sent } = harness(0, undefined, undefined, true);
    try {
      const event = Object.assign(new Event("paste", { cancelable: true }), {
        clipboardData: { getData: () => "", types: ["Files"] },
      });
      input.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(true);
      expect(sent()).toEqual(["\x1b[200~\x1b[201~"]);
    } finally {
      controller.dispose();
    }
  });

  it("offers the prompt both clipboard requests before either read finishes", async () => {
    const onPaste = vi.fn(() => true);
    const { controller, pressPaste, sent } = harness(0, undefined, onPaste);
    try {
      const read = pressPaste();
      expect(onPaste).toHaveBeenCalledWith(expect.any(Promise));
      const menu = Promise.resolve("menu");
      controller.paste(menu);
      expect(onPaste).toHaveBeenLastCalledWith(menu);
      onPaste.mockReturnValue(false);
      read.resolve("key");
      await settle();
      expect(onPaste).toHaveBeenCalledTimes(2);
      expect(sent()).toEqual([]);
    } finally {
      controller.dispose();
    }
  });

  it("orders prompt and terminal pastes without sending prompt text to the PTY", async () => {
    const { controller, pressPaste, sent } = harness(0);
    const insert = vi.fn();
    try {
      expect(controller.deferPaste("ordinary", insert)).toBe(false);
      const read = pressPaste();
      expect(controller.deferPaste(Promise.resolve("first"), insert)).toBe(
        true,
      );
      expect(controller.deferPaste("second", insert)).toBe(true);
      await settle();
      expect(insert).not.toHaveBeenCalled();
      read.resolve("terminal");
      await settle();
      expect(sent()).toEqual(["terminal"]);
      expect(insert.mock.calls).toEqual([["first"], ["second"]]);
    } finally {
      controller.dispose();
    }
  });

  it("releases the menu selection immediately while native input waits its turn", async () => {
    const target = new FakeElement();
    const { controller, model, input, pressPaste } = harness(0, target);
    const nativeInput = vi.fn(() => true);
    model.nativeInput = nativeInput;
    try {
      const first = pressPaste();
      target.dispatchEvent(
        Object.assign(new Event("contextmenu"), { clientX: 5, clientY: 10 }),
      );
      expect(input.value).toBe("selected text");
      controller.paste("second");
      expect(input.value).toBe("");
      pressPaste().resolve("third");
      await settle();
      expect(nativeInput).not.toHaveBeenCalled();

      first.resolve("first");
      await settle();
      expect(nativeInput.mock.calls).toEqual([
        [{ kind: "paste", text: "first" }],
        [{ kind: "paste", text: "second" }],
        [{ kind: "paste", text: "third" }],
      ]);
    } finally {
      controller.dispose();
    }
  });

  it("drains menu pastes when they evict a stalled clipboard read", async () => {
    const { controller, pressPaste, sent } = harness(0);
    try {
      const stalled = pressPaste();
      const texts = Array.from({ length: 32 }, (_, i) => String(i));
      for (const text of texts) controller.paste(text);
      expect(sent()).toEqual(texts);
      stalled.resolve("late");
      await settle();
      expect(sent()).toEqual(texts);
    } finally {
      controller.dispose();
    }
  });

  it("has no release to report outside the key event protocol", async () => {
    const { controller, key, sent } = harness(0);
    key("keydown");
    clipboard.resolve("");
    await settle();
    key("keyup");
    expect(sent()).toEqual(["\x16"]);
    controller.dispose();
  });
});
