import { describe, expect, it } from "vitest";
import {
  encodeTerminalPaste,
  encodeTerminalPasteInput,
  encodeTerminalSubmission,
  enqueueTerminalInput,
  normalizeTerminalPaste,
} from "./terminalInputEncoding";

describe("terminal input encoding", () => {
  it.each([
    "read -r value\r",
    "\n",
    "\x1b[13u",
    "\x1b[13;5u",
    "\x1b[13;1:1u",
    "\x1b[13;1:2u",
    "\x1b[13::13;1:2;13u",
    "\x1b[27;5;13~",
  ])("revokes prompt readiness on accepted submission %j", (text) => {
    const session = { commandTracked: true, writer: { enqueue: () => true } };
    expect(enqueueTerminalInput(session, new TextEncoder().encode(text))).toBe(
      true,
    );
    expect(session.commandTracked).toBe(false);
  });

  it.each(["\x1b[13;1:3u", "\x1b[13;5:3;13u", "\x1b[13::13;1:3u"])(
    "preserves a new prompt on Enter release %j",
    (text) => {
      const session = { commandTracked: true, writer: { enqueue: () => true } };
      enqueueTerminalInput(session, new TextEncoder().encode(text));
      expect(session.commandTracked).toBe(true);
    },
  );

  it("preserves readiness for typing and rejected submissions", () => {
    const session = { commandTracked: true, writer: { enqueue: () => true } };
    enqueueTerminalInput(session, new TextEncoder().encode("read"));
    expect(session.commandTracked).toBe(true);
    session.writer.enqueue = () => false;
    expect(enqueueTerminalInput(session, new TextEncoder().encode("\r"))).toBe(
      false,
    );
    expect(session.commandTracked).toBe(true);
  });

  it("normalizes every line ending to terminal carriage returns", () => {
    expect(normalizeTerminalPaste("a\r\nb\nc\rd")).toBe("a\rb\rc\rd");
  });

  it("only brackets multiline submissions when the mode is enabled", () => {
    expect(encodeTerminalSubmission("one\ntwo", false)).toBe("one\rtwo\r");
    expect(encodeTerminalSubmission("one\ntwo", true)).toBe(
      "\x1b[200~one\rtwo\x1b[201~\r",
    );
    expect(encodeTerminalSubmission("one", true)).toBe("one\r");
  });

  it("neutralizes escape bytes inside bracketed paste payloads", () => {
    expect(encodeTerminalPaste("a\x1b[201~b", true)).toBe(
      "\x1b[200~a␛[201~b\x1b[201~",
    );
  });
  it("applies the same escape protection to single-line command submissions", () => {
    const command = "echo a\x1b[201~b";
    expect(encodeTerminalSubmission(command, true)).toBe(
      `${encodeTerminalPaste(command, true)}\r`,
    );
  });

  it("puts a paste and its Enter in one write the queue takes whole or not at all", () => {
    expect(encodeTerminalPasteInput("a\nb", true, true)).toBe(
      `${encodeTerminalPaste("a\nb", true)}\r`,
    );
    expect(encodeTerminalPasteInput("a\nb", false, false)).toBe("a\rb");
    let queued: Uint8Array[] = [];
    const session = {
      commandTracked: true,
      writer: {
        enqueue: (bytes: Uint8Array) => {
          if (bytes.length > 8) return false;
          queued = [...queued, bytes];
          return true;
        },
      },
    };
    const encode = (text: string) =>
      new TextEncoder().encode(encodeTerminalPasteInput(text, false, true));
    expect(enqueueTerminalInput(session, encode("one\ntwo"))).toBe(true);
    expect(queued).toHaveLength(1);
    expect(session.commandTracked).toBe(false);
    session.commandTracked = true;
    expect(enqueueTerminalInput(session, encode("longer\nline"))).toBe(false);
    expect(queued).toHaveLength(1);
    expect(session.commandTracked).toBe(true);
  });
});
