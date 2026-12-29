import type { GhosttyTerminalModelApi } from "@/features/terminal/ghostty/GhosttyTerminalModel";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  GhosttyInputController,
  type GhosttyInputControllerOptions,
} from "../../../ghostty/input/GhosttyInputController";

/**
 * Replays the DOM event sequences real keyboards and input methods produce and
 * checks that every character reaches the PTY exactly once, in order. The
 * sequences are the documented ones of each platform's text input stack.
 */

type Step =
  | ["keydown" | "keyup", Partial<KeyboardEvent>]
  | ["compositionstart" | "compositionupdate" | "compositionend", string?]
  | ["beforeinput" | "input", string, string?];

function harness(
  over: Pick<GhosttyInputControllerOptions, "isMac" | "onPaste"> = {},
) {
  const pointerTarget = document.createElement("div");
  const input = document.createElement("textarea");
  pointerTarget.append(input);
  const sent: string[] = [];
  const cursor = { x: 4, y: 2 };
  const cell = { width: 10, height: 20 };
  const font = { css: "14px monospace" };
  const model = {
    cols: 80,
    rows: 24,
    modes: () => ({
      alternateScreen: false,
      bracketedPaste: false,
      focusReporting: false,
      mouseTracking: false,
      synchronizedOutput: false,
    }),
    mode: () => false,
    scrollToBottom: () => false,
    scrollPosition: () => ({ offset: 0, history: 0 }),
    scrollBy: () => false,
    cursor: () => ({
      ...cursor,
      visible: true,
      blinking: false,
      style: "block",
    }),
    kittyKeyboardFlags: () => 0,
    encodeKey: (event: { utf8?: string }) =>
      new TextEncoder().encode(event.utf8 ?? ""),
  } as unknown as GhosttyTerminalModelApi;
  const controller = new GhosttyInputController({
    model,
    input,
    pointerTarget,
    imeFont: () => font.css,
    cellSize: () => cell,
    gridShiftY: () => 0,
    isMac: over.isMac ?? false,
    onPaste: over.onPaste,
    onCopy: () => false,
    onData: (bytes) => sent.push(new TextDecoder().decode(bytes)),
  });
  const play = (steps: readonly Step[]) => {
    for (const [type, a, b] of steps) {
      if (type === "keydown" || type === "keyup") {
        input.dispatchEvent(
          Object.assign(new Event(type, { bubbles: true, cancelable: true }), {
            key: "",
            code: "",
            keyCode: 0,
            altKey: false,
            ctrlKey: false,
            metaKey: false,
            shiftKey: false,
            repeat: false,
            isComposing: false,
            getModifierState: () => false,
            ...(a as Partial<KeyboardEvent>),
          }),
        );
      } else if (type === "beforeinput" || type === "input") {
        input.dispatchEvent(
          Object.assign(
            new Event(type, { cancelable: type === "beforeinput" }),
            {
              inputType: b ?? "insertText",
              data: a,
              isComposing: false,
            },
          ),
        );
      } else {
        input.dispatchEvent(Object.assign(new Event(type), { data: a ?? "" }));
      }
    }
  };
  return { input, sent, cursor, cell, font, controller, play, text: () => sent.join("") };
}

describe("text input traces", () => {
  let h: ReturnType<typeof harness>;
  afterEach(() => h.controller.dispose());

  it("types a plain accented key once, even if the platform also commits it", () => {
    h = harness();
    h.play([
      ["keydown", { key: "ñ", code: "Semicolon", keyCode: 192 }],
      ["beforeinput", "ñ"],
      ["keyup", { key: "ñ", code: "Semicolon", keyCode: 192 }],
    ]);
    expect(h.text()).toBe("ñ");
  });

  it("types the same character repeatedly without losing any", () => {
    h = harness();
    for (let i = 0; i < 5; i++)
      h.play([
        ["keydown", { key: "ñ", code: "Semicolon", keyCode: 192 }],
        ["keyup", { key: "ñ", code: "Semicolon", keyCode: 192 }],
      ]);
    expect(h.text()).toBe("ñññññ");
  });

  it("commits a macOS dead-key sequence once (Option+e, e)", () => {
    h = harness({ isMac: true });
    h.play([
      ["keydown", { key: "Dead", code: "KeyE", keyCode: 229, altKey: true }],
      ["compositionstart"],
      ["compositionupdate", "´"],
      ["keyup", { key: "e", code: "KeyE", keyCode: 69 }],
      ["keydown", { key: "e", code: "KeyE", keyCode: 229, isComposing: true }],
      ["compositionend", "é"],
      ["beforeinput", "é", "insertFromComposition"],
      ["keyup", { key: "e", code: "KeyE", keyCode: 69 }],
    ]);
    expect(h.text()).toBe("é");
  });

  it("commits a GTK dead-key compose with composition events and a trailing insertText once", () => {
    h = harness();
    h.play([
      ["keydown", { key: "Dead", code: "Quote", keyCode: 229 }],
      ["compositionstart"],
      ["compositionupdate", "¨"],
      ["keydown", { key: "o", code: "KeyO", keyCode: 229, isComposing: true }],
      ["compositionend", "ö"],
      ["beforeinput", "ö"],
    ]);
    expect(h.text()).toBe("ö");
  });

  it("commits a GTK input-method string that arrives without any composition event", () => {
    h = harness();
    h.play([
      ["keydown", { key: "Unidentified", code: "", keyCode: 229 }],
      ["beforeinput", "我"],
      ["keyup", { key: "Unidentified", code: "", keyCode: 229 }],
      ["keydown", { key: "Process", code: "", keyCode: 229 }],
      ["beforeinput", "本机"],
    ]);
    expect(h.text()).toBe("我本机");
  });

  it("does not replay earlier commits on later keystrokes (fcitx5 pinyin)", () => {
    h = harness();
    for (const word of ["我本机", "打字", "你好"])
      h.play([
        ["keydown", { key: "Process", keyCode: 229, isComposing: true }],
        ["compositionstart"],
        ["compositionupdate", "pinyin"],
        ["compositionend", word],
        ["beforeinput", word],
        ["keyup", { key: "Process", keyCode: 229 }],
      ]);
    expect(h.text()).toBe("我本机打字你好");
    expect(h.input.value).toBe("");
  });

  it("sends nothing while a composition is open and the text at its end", () => {
    h = harness();
    h.play([
      ["compositionstart"],
      ["keydown", { key: "Process", keyCode: 229, isComposing: true }],
      ["beforeinput", "n", "insertCompositionText"],
      ["compositionupdate", "ni"],
      ["keydown", { key: "ArrowDown", keyCode: 229, isComposing: true }],
      ["keydown", { key: "Enter", keyCode: 229, isComposing: true }],
    ]);
    expect(h.sent).toEqual([]);
    h.play([["compositionend", "你"]]);
    expect(h.text()).toBe("你");
  });

  it("does not submit when Safari reports the committing Enter after compositionend", () => {
    h = harness({ isMac: true });
    h.play([
      ["compositionstart"],
      ["compositionupdate", "nihao"],
      ["compositionend", "你好"],
      ["keydown", { key: "Enter", code: "Enter", keyCode: 229 }],
      ["keyup", { key: "Enter", code: "Enter", keyCode: 13 }],
    ]);
    expect(h.text()).toBe("你好");
  });

  it.each(["beforeinput", "input"] as const)(
    "keeps overlapping Doubao commits delivered by %s before keydown",
    (type) => {
      h = harness({ isMac: true });
      const typed = "qwer1234qqqq";
      for (const character of typed)
        h.play([
          [type, character],
          ["keydown", { key: character, code: "", keyCode: 229 }],
        ]);
      for (const character of typed)
        h.play([["keyup", { key: character, code: "", keyCode: 229 }]]);
      expect(h.text()).toBe(typed);
    },
  );

  it("emits one character per macOS key or composition even with both input events", () => {
    h = harness({ isMac: true });
    for (let i = 0; i < 2; i++)
      h.play([
        ["keydown", { key: "q", code: "KeyQ", keyCode: 81 }],
        ["beforeinput", "q"],
        ["input", "q"],
        ["keyup", { key: "q", code: "KeyQ", keyCode: 81 }],
      ]);
    h.play([
      ["compositionstart"],
      ["input", "n"],
      ["compositionend", "你"],
      ["beforeinput", "你"],
      ["input", "你"],
    ]);
    expect(h.text()).toBe("qq你");
  });

  it.each(["input", "beforeinput"] as const)(
    "keeps an identical %s commit after the preceding key was released",
    (type) => {
      h = harness({ isMac: type === "input" });
      h.play([
        ["keydown", { key: "q", code: "KeyQ", keyCode: 81 }],
        ["keyup", { key: "q", code: "KeyQ", keyCode: 81 }],
        [type, "q"],
        ["keydown", { key: "q", code: "", keyCode: 229 }],
      ]);
      expect(h.text()).toBe("qq");
    },
  );

  it("keeps a direct accent key after the same character was composed on GTK", () => {
    h = harness();
    h.play([
      ["compositionstart"],
      ["compositionend", "é"],
      ["beforeinput", "é"],
      ["keyup", { key: "e", code: "KeyE", keyCode: 69 }],
      ["keydown", { key: "é", code: "Digit2", keyCode: 50 }],
    ]);
    // The handled keydown prevents the browser from sending another beforeinput.
    expect(h.text()).toBe("éé");
  });

  it("keeps a keystroke identical to the preceding paste", () => {
    h = harness({ isMac: true });
    h.controller.paste("q");
    h.play([
      ["keydown", { key: "q", code: "KeyQ", keyCode: 81 }],
      ["beforeinput", "q"],
      ["input", "q"],
    ]);
    expect(h.text()).toBe("qq");
  });

  it.each(["direct", "beforeinput"] as const)(
    "keeps the next input after a prompt handles a %s paste",
    (source) => {
      const onPaste = vi.fn(() => true);
      h = harness({ isMac: true, onPaste });
      h.play([["keydown", { key: "q", code: "KeyQ", keyCode: 81 }]]);
      if (source === "direct") h.controller.paste("prompt");
      else h.play([["beforeinput", "prompt", "insertFromPaste"]]);
      h.play([["input", "q"]]);
      expect(onPaste).toHaveBeenCalledExactlyOnceWith("prompt");
      expect(h.text()).toBe("qq");
    },
  );

  it("starts a separate commit after focus returns or a new composition starts", () => {
    h = harness({ isMac: true });
    h.play([["keydown", { key: "q", code: "KeyQ", keyCode: 81 }]]);
    h.input.dispatchEvent(new Event("blur"));
    h.input.dispatchEvent(new Event("focus"));
    h.play([["input", "q"]]);
    expect(h.text()).toBe("qq");
    h.play([["compositionstart"], ["compositionend", "q"]]);
    expect(h.text()).toBe("qqq");
    h.play([
      ["beforeinput", "q"],
      ["input", "q"],
    ]);
    expect(h.text()).toBe("qqq");
  });

  it("ignores input notifications for paste, deletion and preedit", () => {
    h = harness({ isMac: true });
    h.input.dispatchEvent(
      Object.assign(new Event("input"), {
        inputType: "insertText",
        data: "preedit",
        isComposing: true,
      }),
    );
    h.play([
      ["input", "pasted", "insertFromPaste"],
      ["input", "removed", "deleteContentBackward"],
      ["input", "transient", "insertCompositionText"],
    ]);
    expect(h.text()).toBe("");
  });

  it("keeps the input-only fallback scoped to macOS", () => {
    h = harness({ isMac: false });
    h.play([
      ["input", "ignored"],
      ["beforeinput", "committed"],
    ]);
    expect(h.text()).toBe("committed");
  });

  it("keeps fast typing on a plain keyboard intact", () => {
    h = harness({ isMac: true });
    const typed = "pwd clear hello";
    const steps: Step[] = [];
    for (const character of typed) {
      const code =
        character === " " ? "Space" : `Key${character.toUpperCase()}`;
      steps.push(["keydown", { key: character, code, keyCode: 65 }]);
    }
    for (const character of typed) {
      const code =
        character === " " ? "Space" : `Key${character.toUpperCase()}`;
      steps.push(["keyup", { key: character, code, keyCode: 65 }]);
    }
    h.play(steps);
    expect(h.text()).toBe(typed);
  });

  describe("composition anchor", () => {
    it("previews Zhuyin at the cursor and sends only the committed text", async () => {
      h = harness();
      await vi.dynamicImportSettled();
      h.play([["compositionstart"], ["compositionupdate", "ㄋ"]]);
      const preview = h.input.nextElementSibling as HTMLElement;
      expect(preview?.textContent).toBe("ㄋ");
      expect(preview.style.left).toBe("40px");
      expect(preview.style.top).toBe("40px");
      h.play([["compositionupdate", "ㄋㄧˇ"]]);
      expect(preview.textContent).toBe("ㄋㄧˇ");
      expect(h.sent).toEqual([]);
      h.play([
        ["compositionend", "你"],
        ["input", "你"],
      ]);
      expect(h.input.nextElementSibling).toBeNull();
      expect(h.sent).toEqual(["你"]);
    });

    it("shows what was typed before the anchor had loaded", async () => {
      h = harness();
      h.play([["compositionstart"], ["compositionupdate", "ㄋ"]]);
      await vi.dynamicImportSettled();
      expect(h.input.nextElementSibling?.textContent).toBe("ㄋ");
      h.play([["compositionend", "你"]]);
      expect(h.input.nextElementSibling).toBeNull();
      expect(h.sent).toEqual(["你"]);
    });

    it("shows nothing when the composition ended before the anchor had loaded", async () => {
      h = harness();
      h.play([
        ["compositionstart"],
        ["compositionupdate", "か"],
        ["compositionend", ""],
      ]);
      await vi.dynamicImportSettled();
      expect(h.input.nextElementSibling).toBeNull();
    });

    it("follows a new size and font while composing", async () => {
      h = harness();
      await vi.dynamicImportSettled();
      h.controller.layoutChanged();
      expect(h.input.style.left).toBe("");
      h.play([["compositionstart"], ["compositionupdate", "か"]]);
      const preview = h.input.nextElementSibling as HTMLElement;
      Object.assign(h.cell, { width: 12, height: 24 });
      h.cursor.x = 3;
      h.font.css = "17px monospace";
      h.controller.layoutChanged();
      for (const { style } of [h.input, preview]) {
        expect(style.left).toBe("36px");
        expect(style.top).toBe("48px");
        expect(style.lineHeight).toBe("24px");
      }
      expect(preview.style.font).toContain("17px");
      expect(preview.textContent).toBe("か");
      h.play([["compositionend", ""]]);
      expect(h.input.style.left).toBe("");
    });

    it("clears uncommitted kana on cancellation or blur", async () => {
      h = harness();
      await vi.dynamicImportSettled();
      h.play([["compositionstart"], ["compositionupdate", "かな"]]);
      expect(h.input.nextElementSibling?.textContent).toBe("かな");
      h.play([["compositionend", ""]]);
      expect(h.input.nextElementSibling).toBeNull();
      h.play([["compositionstart"], ["compositionupdate", "か"]]);
      h.input.dispatchEvent(new Event("blur"));
      expect(h.input.nextElementSibling).toBeNull();
      expect(h.sent).toEqual([]);
    });

    it("moves the input onto the cursor cell for the composition and back", async () => {
      h = harness();
      await vi.dynamicImportSettled();
      h.input.style.left = "0px";
      h.input.style.top = "0px";
      h.input.style.width = "1px";
      h.input.style.height = "1px";
      h.play([["compositionstart"]]);
      expect(h.input.style.left).toBe("40px");
      expect(h.input.style.top).toBe("40px");
      expect(h.input.style.width).toBe("10px");
      expect(h.input.style.height).toBe("20px");
      h.play([["compositionend", "あ"]]);
      expect(h.input.style.left).toBe("0px");
      expect(h.input.style.top).toBe("0px");
      expect(h.input.style.width).toBe("1px");
      expect(h.input.style.height).toBe("1px");
    });

    it("stays put while the program keeps moving the cursor", async () => {
      h = harness();
      await vi.dynamicImportSettled();
      h.play([["compositionstart"]]);
      for (let i = 0; i < 20; i++) {
        h.cursor.x = 10 + i;
        h.cursor.y = i;
        h.play([["compositionupdate", "ni"]]);
      }
      expect(h.input.style.left).toBe("40px");
      expect(h.input.style.top).toBe("40px");
    });

    it("never rewrites the field while composing", async () => {
      h = harness({ isMac: true });
      await vi.dynamicImportSettled();
      h.input.value = "preedit";
      h.input.setSelectionRange(2, 4);
      h.play([["compositionstart"]]);
      const value = vi.spyOn(h.input, "value", "set");
      h.play([
        ["compositionupdate", "ni"],
        ["keydown", { key: "Process", keyCode: 229, isComposing: true }],
        ["keyup", { key: "Process", keyCode: 229 }],
      ]);
      expect(value).not.toHaveBeenCalled();
      expect(h.input.selectionStart).toBe(2);
      expect(h.input.selectionEnd).toBe(4);
    });

    it("restores the field when focus leaves mid-composition", async () => {
      h = harness();
      await vi.dynamicImportSettled();
      h.input.style.left = "0px";
      h.play([["compositionstart"]]);
      h.input.dispatchEvent(new Event("blur"));
      expect(h.input.style.left).toBe("0px");
    });
  });
});
